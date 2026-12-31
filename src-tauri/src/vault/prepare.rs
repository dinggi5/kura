// 블록 고정 스냅샷에서 금고 작업을 검증·시뮬레이션하고, 그 결과로 조립한 요청만 서명한다.
use super::abi::{self, IKuraVault, IKuraVaultFactory};
use super::intent::{bad, history_meta, HistoryMeta, NormalizedVaultIntent, Withdraw};
use super::state::{check_factory, decode_vault_header, vault_batch, vault_header_calls};
use super::VaultPreview;
use crate::chain::{chain_by_id, ChainConfig, IERC20};
use crate::simulate::multicall::{call3, decode_call, decode_word, eth_balance, Call3, CallResult};
use crate::simulate::rpc::{pinned, Rpc, Snapshot};
use crate::simulate::transfer::{decode_usdc_state, isBlacklistedCall, usdc_state_calls};
use crate::simulate::{fees, SimError, SimulationStatus};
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
    url: String,
    policy_epoch: u64,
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

/// 금고 확인 묶음에 긴급 회수 자산 조회를 덧붙여 한 번에 읽는다(직접 서명·콜데이터 공용).
/// 자산 검사 결과는 따로 돌려줘 금고 확인 오류가 먼저 나가게 한다.
pub(super) async fn batch_with_asset(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    mut calls: Vec<Call3>,
    asset: Withdraw,
    amount: U256,
) -> Result<(Vec<CallResult>, Result<(), SimError>), SimError> {
    let base = calls.len();
    let token = match asset {
        Withdraw::Usdc => {
            calls.push(call3(chain.usdc_address, IERC20::balanceOfCall { owner: vault }));
            None
        }
        Withdraw::Eth => {
            calls.push(eth_balance(vault));
            None
        }
        Withdraw::Erc20(token) => Some(token),
    };
    let token_code = async {
        match token {
            Some(token) => at.has_code(token).await.map(Some),
            None => Ok(None),
        }
    };
    let (res, token_code) = tokio::join!(vault_batch(at, chain, vault, calls), token_code);
    let mut res = res?;
    let enough = |code| {
        let held = decode_word(&res[base])?;
        if held < amount {
            return Err(bad(code));
        }
        Ok(())
    };
    let checked = match asset {
        Withdraw::Usdc => enough("USDC_BALANCE"),
        Withdraw::Eth => enough("VAULT_ETH_BALANCE"),
        Withdraw::Erc20(_) => match token_code {
            Ok(Some(true)) => Ok(()),
            Ok(_) => Err(bad("TOKEN_CODE")),
            Err(e) => Err(e),
        },
    };
    res.truncate(base);
    Ok((res, checked))
}

fn with_eth(mut calls: Vec<Call3>, from: Address) -> Vec<Call3> {
    calls.push(eth_balance(from));
    calls
}

/// 팩토리·금고·권한·자산 확인과 서명자 ETH 잔액을 한 묶음으로 읽는다. 오류 순서는 팩토리 → 등록 → 토큰 → 권한 → 자산이다.
async fn precheck(
    at: &Snapshot,
    chain: ChainConfig,
    factory: Address,
    from: Address,
    intent: &NormalizedVaultIntent,
) -> Result<(Pre, U256), SimError> {
    use NormalizedVaultIntent::*;
    let header = |vault| vault_header_calls(factory, vault);
    let pre = |vault, owner| Pre { vault, owner, to: vault };
    let owned = |res: &[CallResult]| match decode_vault_header(chain, &res[..4])? {
        owner if owner == from => Ok(owner),
        _ => Err(SimError::failed("NOT_OWNER")),
    };
    let last = |res: &[CallResult]| decode_word(&res[res.len() - 1]);
    let usdc_intent = |from, to, amount| Intent { asset: Asset::Usdc, from, to, amount };
    Ok(match *intent {
        CreateVault { owner, ref policy, salt } => {
            let call = IKuraVaultFactory::predictVaultAddressCall {
                deployer: from,
                owner,
                userSalt: salt,
            };
            let calls = vec![call3(factory, IKuraVaultFactory::usdcCall {}), call3(factory, call)];
            let res = at.aggregate3(with_eth(calls, from)).await?;
            check_factory(chain, &res[0])?;
            let predicted = decode_call::<IKuraVaultFactory::predictVaultAddressCall>(&res[1])?;
            if predicted.is_zero() {
                return Err(SimError::mismatch("VAULT_PREDICTION"));
            }
            if at.has_code(predicted).await? {
                return Err(bad("ALREADY_DEPLOYED"));
            }
            if policy.destination == predicted {
                return Err(bad("INVALID_DESTINATION"));
            }
            (pre(predicted, owner), last(&res)?)
        }
        Deposit { vault, amount } => {
            let usdc = usdc_intent(from, vault, amount);
            let mut calls = header(vault);
            calls.extend(usdc_state_calls(chain, usdc));
            let res = vault_batch(at, chain, vault, with_eth(calls, from)).await?;
            let owner = decode_vault_header(chain, &res[..4])?;
            decode_usdc_state(at, chain.usdc_address, usdc, &res[4..9]).await?;
            (pre(vault, owner), last(&res)?)
        }
        Pull { vault, amount } => {
            let mut calls = header(vault);
            calls.extend([
                call3(vault, IKuraVault::pausedCall {}),
                call3(vault, IKuraVault::policyCall {}),
                call3(vault, IKuraVault::remainingInPeriodCall {}),
            ]);
            // 받는 주소가 서명자 자신인 일반적인 경우 USDC 확인까지 한 번에 끝낸다.
            calls.extend(usdc_state_calls(chain, usdc_intent(vault, from, amount)));
            let res = vault_batch(at, chain, vault, with_eth(calls, from)).await?;
            let owner = decode_vault_header(chain, &res[..4])?;
            let is_paused = decode_call::<IKuraVault::pausedCall>(&res[4])?;
            let policy = decode_call::<IKuraVault::policyCall>(&res[5])?;
            let remaining = decode_call::<IKuraVault::remainingInPeriodCall>(&res[6])?;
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
            let to = policy.destination;
            let mut usdc = res[7..12].to_vec();
            if to != from {
                let usdc_addr = chain.usdc_address;
                let extra = at
                    .aggregate3(vec![
                        call3(usdc_addr, isBlacklistedCall { account: to }),
                        call3(usdc_addr, IERC20::balanceOfCall { owner: to }),
                    ])
                    .await?;
                (usdc[2], usdc[4]) = (extra[0].clone(), extra[1].clone());
            }
            decode_usdc_state(at, chain.usdc_address, usdc_intent(vault, to, amount), &usdc).await?;
            (Pre { vault, owner, to }, last(&res)?)
        }
        SetPolicy { vault, .. } => {
            let res = vault_batch(at, chain, vault, with_eth(header(vault), from)).await?;
            (pre(vault, owned(&res)?), last(&res)?)
        }
        Pause { vault } | Unpause { vault } => {
            let mut calls = header(vault);
            calls.push(call3(vault, IKuraVault::pausedCall {}));
            let res = vault_batch(at, chain, vault, with_eth(calls, from)).await?;
            let owner = owned(&res)?;
            match (decode_call::<IKuraVault::pausedCall>(&res[4])?, matches!(intent, Pause { .. })) {
                (true, true) => return Err(bad("ALREADY_PAUSED")),
                (false, false) => return Err(bad("NOT_PAUSED")),
                _ => (pre(vault, owner), last(&res)?),
            }
        }
        EmergencyWithdraw { vault, asset, to, amount } => {
            let calls = with_eth(header(vault), from);
            let (res, asset_ok) = batch_with_asset(at, chain, vault, calls, asset, amount).await?;
            let owner = owned(&res)?;
            asset_ok?;
            (Pre { vault, owner, to }, last(&res)?)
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
            let (pre, nonce, priority) = tokio::join!(
                precheck(&at, chain, factory, from, &intent),
                at.nonce(from),
                at.priority(),
            );
            let (pre, eth) = pre?;
            let (nonce, priority) = (nonce?, priority?);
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
                url: at.url,
                policy_epoch: at.policy_epoch,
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
) -> Result<(Rpc, String, u64, TxEnvelope, Vec<u8>), SimError> {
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
    Ok((checked.provider, checked.url, checked.policy_epoch, verified, raw))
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
