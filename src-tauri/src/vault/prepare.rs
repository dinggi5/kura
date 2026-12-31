// 블록 고정 스냅샷에서 금고 작업을 검증·시뮬레이션하고, 그 결과로 조립한 요청만 서명한다.
use super::abi::{self, IKuraVault, IKuraVaultFactory};
use super::intent::{bad, history_meta, HistoryMeta, NormalizedVaultIntent, Withdraw};
use super::query::{owned_by, vault_owner, verify_factory, view};
use super::VaultPreview;
use crate::chain::{chain_by_id, ChainConfig, IERC20};
use crate::simulate::rpc::{pinned, Rpc, Snapshot};
use crate::simulate::{fees, transfer::usdc_state, SimError, SimulationStatus};
use crate::transfer::prepare::{Asset, Intent};
use crate::wallet::Account;
use alloy::consensus::{SignableTransaction, TxEnvelope};
use alloy::network::{
    eip2718::{Decodable2718, Encodable2718},
    EthereumWallet, NetworkTransactionBuilder,
};
use alloy::primitives::{Address, TxKind, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;

// 검증을 마친 요청만 서명 함수로 넘긴다. 외부에서 요청을 바꾸거나 다시 서명할 수 없다.
pub(super) struct CheckedVaultTx {
    request: TransactionRequest,
    provider: Rpc,
    expected_target: Address,
    expected_raw_abi: Vec<u8>,
    pub vault_address: Address,
    pub destination: Address,
    pub onchain_owner: Address,
    pub is_external_owner: bool,
    pub fee_ceiling: U256,
    pub preview: VaultPreview,
    pub history: HistoryMeta,
}

struct Pre {
    vault: Address,
    owner: Address,
    to: Address,
}

/// `emergencyWithdraw` 자산의 온체인 잔액·코드 존재 여부를 사전 검증한다(직접 서명·콜데이터 공용).
pub(super) async fn precheck_emergency_asset(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    asset: Withdraw,
    amount: U256,
) -> Result<(), SimError> {
    match asset {
        Withdraw::Usdc => {
            let held = view(at, chain.usdc_address, IERC20::balanceOfCall { owner: vault });
            if held.await? < amount {
                return Err(bad("USDC_BALANCE"));
            }
        }
        Withdraw::Eth if at.balance(vault).await? < amount => {
            return Err(bad("VAULT_ETH_BALANCE"));
        }
        Withdraw::Erc20(token) if !at.has_code(token).await? => return Err(bad("TOKEN_CODE")),
        Withdraw::Eth | Withdraw::Erc20(_) => {}
    }
    Ok(())
}

async fn precheck(
    at: &Snapshot,
    chain: ChainConfig,
    factory: Address,
    from: Address,
    intent: &NormalizedVaultIntent,
) -> Result<Pre, SimError> {
    use NormalizedVaultIntent::*;
    let usdc = |from, to, amount| usdc_state(at, chain, Intent { asset: Asset::Usdc, from, to, amount });
    let paused = |vault| view(at, vault, IKuraVault::pausedCall {});
    let pre = |vault, owner| Pre { vault, owner, to: vault };
    Ok(match *intent {
        CreateVault { owner, ref policy, salt } => {
            let call = IKuraVaultFactory::predictVaultAddressCall { deployer: from, owner, userSalt: salt };
            let (fac, predicted) = tokio::join!(
                verify_factory(at, chain, factory),
                view(at, factory, call),
            );
            fac?;
            let predicted = predicted?;
            if predicted.is_zero() {
                return Err(SimError::mismatch("VAULT_PREDICTION"));
            }
            if at.has_code(predicted).await? {
                return Err(bad("ALREADY_DEPLOYED"));
            }
            if policy.destination == predicted {
                return Err(bad("INVALID_DESTINATION"));
            }
            pre(predicted, owner)
        }
        Deposit { vault, amount } => {
            let (owner, usdc_res) = tokio::join!(
                vault_owner(at, chain, vault),
                usdc(from, vault, amount),
            );
            let owner = owner?;
            usdc_res?;
            pre(vault, owner)
        }
        Pull { vault, amount } => {
            let (owner, is_paused, policy, remaining) = tokio::join!(
                vault_owner(at, chain, vault),
                paused(vault),
                view(at, vault, IKuraVault::policyCall {}),
                view(at, vault, IKuraVault::remainingInPeriodCall {}),
            );
            let (owner, is_paused, policy, remaining) = (owner?, is_paused?, policy?, remaining?);
            let code = match () {
                _ if is_paused => "VAULT_PAUSED",
                _ if policy.spender != from => "NOT_SPENDER",
                _ if at.head.timestamp > policy.validUntil => "SESSION_EXPIRED",
                _ if amount > U256::from(policy.perTxLimit) => "EXCEEDS_PER_TX_LIMIT",
                _ if amount > remaining => "EXCEEDS_PERIOD_LIMIT",
                _ => "",
            };
            if !code.is_empty() {
                return Err(bad(code));
            }
            usdc(vault, policy.destination, amount).await?;
            Pre { vault, owner, to: policy.destination }
        }
        SetPolicy { vault, .. } => pre(vault, owned_by(at, chain, vault, from).await?),
        Pause { vault } | Unpause { vault } => {
            let (owner, is_paused) = tokio::join!(
                owned_by(at, chain, vault, from),
                paused(vault),
            );
            let (owner, is_paused) = (owner?, is_paused?);
            match (is_paused, matches!(intent, Pause { .. })) {
                (true, true) => return Err(bad("ALREADY_PAUSED")),
                (false, false) => return Err(bad("NOT_PAUSED")),
                _ => pre(vault, owner),
            }
        }
        EmergencyWithdraw { vault, asset, to, amount } => {
            let (owner, asset_ok) = tokio::join!(
                owned_by(at, chain, vault, from),
                precheck_emergency_asset(at, chain, vault, asset, amount),
            );
            let owner = owner?;
            asset_ok?;
            Pre { vault, owner, to }
        }
    })
}

fn check_return(intent: &NormalizedVaultIntent, out: &[u8], vault: Address) -> Result<(), SimError> {
    match intent {
        NormalizedVaultIntent::Deposit { .. } if out != U256::ONE.to_be_bytes::<32>() => {
            Err(bad("USDC_TRANSFER"))
        }
        NormalizedVaultIntent::CreateVault { .. }
            if out.len() != 32 || out[..12] != [0u8; 12] || out[12..] != vault[..] =>
        {
            Err(SimError::mismatch("VAULT_PREDICTION"))
        }
        _ => Ok(()),
    }
}

/// 미리보기와 실행이 같은 검증을 거친다. 실행 시에는 이 호출의 결과만 서명한다.
pub(super) async fn checked_vault_tx(
    url: &str,
    chain: ChainConfig,
    from: Address,
    intent: NormalizedVaultIntent,
    wallet_accounts: &[Account],
) -> Result<CheckedVaultTx, SimError> {
    let factory = chain.vault_factory.ok_or(bad("VAULT_UNAVAILABLE"))?;
    if from.is_zero() {
        return Err(bad("INVALID_ADDRESS"));
    }
    pinned(url, chain, |at| {
        let intent = intent.clone();
        async move {
            // 사전 검증(팩토리·금고·권한·자산)과 서명자 계정 상태(nonce·priority·ETH)를 같은 RTT 로 병렬 조회한다.
            let (pre, nonce, priority, eth) = tokio::join!(
                precheck(&at, chain, factory, from, &intent),
                at.nonce(from),
                at.priority(),
                at.balance(from),
            );
            let pre = pre?;
            let (nonce, priority, eth) = (nonce?, priority?, eth?);
            let raw = intent.raw_abi(chain);
            let target = intent.target(chain, factory);
            let mut tx = TransactionRequest::default()
                .from(from)
                .to(target)
                .value(U256::ZERO)
                .input(abi::encode_with_suffix(raw.clone()).into());
            tx.chain_id = Some(chain.chain_id);
            // eth_call(커스텀 리버트 해석)과 eth_estimateGas 를 병렬 실행하되 리버트 오류를 우선 반환한다.
            let (call_res, est_res) = tokio::join!(at.call_or_revert(&tx), at.estimate(&tx));
            let out = match call_res? {
                Ok(out) => out,
                Err(data) => {
                    let code = abi::decode_revert_error(&data).map_or("EXECUTION_FAILED", |e| e.0);
                    return Err(bad(code));
                }
            };
            check_return(&intent, &out, pre.vault)?;
            let estimate = est_res?;
            if estimate == 0 {
                return Err(bad("GAS_LIMIT"));
            }
            let (cap, tip) = fees::prices(at.head.base_fee_per_gas, priority)?;
            tx.nonce = Some(nonce);
            tx.gas = Some(estimate);
            tx.max_fee_per_gas = Some(cap);
            tx.max_priority_fee_per_gas = Some(tip);
            let fees = fees::quote(&at, &tx, estimate).await?;
            if fees.estimated > fees.ceiling {
                return Err(SimError::mismatch("FEE_CEILING"));
            }
            if eth < fees.ceiling {
                return Err(bad("ETH_BALANCE"));
            }
            let is_external_owner = !wallet_accounts
                .iter()
                .any(|a| a.address.parse::<Address>().ok() == Some(pre.owner));
            let preview = VaultPreview {
                status: SimulationStatus::Ok,
                action_kind: intent.kind(),
                chain_id: chain.chain_id,
                target_contract: target.to_string(),
                vault_address: pre.vault.to_string(),
                recipient: pre.to.to_string(),
                onchain_owner: pre.owner.to_string(),
                is_external_owner,
                block_number: at.head.number.to_string(),
                block_hash: at.head.hash.to_string(),
                block_timestamp: at.head.timestamp,
                checked_at: crate::store::now_secs(),
                gas_estimate: Some(estimate.to_string()),
                estimated_fee_wei: Some(fees.estimated.to_string()),
                fee_ceiling_wei: Some(fees.ceiling.to_string()),
                review_id: None,
                error_code: None,
                detail: None,
            };
            Ok(CheckedVaultTx {
                history: history_meta(&intent, chain, pre.to),
                request: tx,
                provider: at.provider,
                expected_target: target,
                expected_raw_abi: raw,
                vault_address: pre.vault,
                destination: pre.to,
                onchain_owner: pre.owner,
                is_external_owner,
                fee_ceiling: fees.ceiling,
                preview,
            })
        }
    })
    .await
}

pub(super) async fn sign_and_verify(
    signer: &PrivateKeySigner,
    checked: CheckedVaultTx,
) -> Result<(Rpc, TxEnvelope, Vec<u8>), SimError> {
    let request = checked.request;
    if request.from != Some(signer.address()) {
        return Err(SimError::INVALID_TX);
    }
    let wallet = EthereumWallet::from(signer.clone());
    let envelope = request
        .clone()
        .build(&wallet)
        .await
        .map_err(|_| bad("SIGNING"))?;
    let raw = envelope.encoded_2718();
    let verified = verify_envelope(
        &raw,
        &request,
        checked.expected_target,
        &checked.expected_raw_abi,
    )?;
    Ok((checked.provider, verified, raw))
}

/// 서명 결과를 다시 풀어 검증한 요청과 필드 전체·서명 주체·접미사까지 대조한다.
pub(super) fn verify_envelope(
    raw: &[u8],
    request: &TransactionRequest,
    expected_target: Address,
    expected_raw_abi: &[u8],
) -> Result<TxEnvelope, SimError> {
    let invalid = SimError::INVALID_TX;
    let from = request.from.ok_or(invalid)?;
    let _ = request.input.unique_input().map_err(|_| invalid)?;
    let mut rest = raw;
    let decoded = TxEnvelope::decode_2718(&mut rest).map_err(|_| invalid)?;
    let expected = request.clone().build_1559().map_err(|_| invalid)?;
    if !rest.is_empty()
        || decoded.as_eip1559().map(|s| s.tx()) != Some(&expected)
        || !expected.access_list.is_empty()
        || !expected.value.is_zero()
        || expected.to != TxKind::Call(expected_target)
        || chain_by_id(expected.chain_id).and_then(|c| c.vault_factory).is_none()
        || !abi::verify_calldata_matches(expected.input.as_ref(), expected_raw_abi)
        || decoded
            .signature()
            .recover_address_from_prehash(&expected.signature_hash())
            .map_err(|_| invalid)?
            != from
    {
        return Err(invalid);
    }
    Ok(decoded)
}
