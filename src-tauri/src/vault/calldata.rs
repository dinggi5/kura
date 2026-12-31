// 외부(콜드) 지갑이 소유한 금고의 관리 거래 콜데이터를 만든다. 서명·제출은 소유자 지갑이 맡는다.
use super::abi::{self, IKuraVault};
use super::intent::{bad, history_meta, NormalizedVaultIntent};
use super::prepare::batch_with_asset;
use super::query::rpc_url;
use super::state::{decode_vault_header, vault_batch, vault_header_calls};
use super::{ensure_target, sim_message, storage, units_text, VaultCalldata, VaultOwnerAction};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::FINANCE_GATE;
use crate::i18n::{tf, ts};
use crate::seal::gate::{checked_settings, BLOCKED};
use crate::simulate::multicall::{call3, decode_call};
use crate::simulate::{rpc::pinned, SimError};
use crate::wallet::identity::current_root_owner;
use alloy::primitives::{hex, Address, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;

/// 순수 ABI 와 Kura 접미사 부착본을 함께 돌려 지갑 화면에서 대조할 수 있게 한다.
pub(super) fn encode_owner_calldata(
    intent: &NormalizedVaultIntent,
    chain: ChainConfig,
    owner: Address,
) -> Result<VaultCalldata, SimError> {
    use NormalizedVaultIntent::*;
    let vault = intent.target(chain, Address::ZERO);
    let (function_signature, summary) = match intent {
        Pause { .. } => (
            IKuraVault::pauseCall::SIGNATURE,
            ts!("금고 충전을 정지합니다.", "Pause pulls from the vault.").to_string(),
        ),
        Unpause { .. } => (
            IKuraVault::unpauseCall::SIGNATURE,
            ts!("금고 충전을 다시 엽니다.", "Resume pulls from the vault.").to_string(),
        ),
        SetPolicy { policy, .. } => {
            let (spender, destination) = (policy.spender, policy.destination);
            let per_tx = units_text(U256::from(policy.perTxLimit), chain.usdc_decimals);
            let period = units_text(U256::from(policy.periodLimit), chain.usdc_decimals);
            let secs = policy.periodDuration;
            let expiry = if policy.validUntil == u64::MAX {
                ts!("무기한", "no expiry").to_string()
            } else {
                tf!("만료 {}", "expires {}", policy.validUntil)
            };
            (
                IKuraVault::setPolicyCall::SIGNATURE,
                tf!(
                    "충전 계정 {spender}, 받는 주소 {destination}, 1회 {per_tx} USDC, {secs}초마다 {period} USDC({expiry})로 정책을 바꿉니다.",
                    "Set the policy: spender {spender}, destination {destination}, {per_tx} USDC per pull, {period} USDC every {secs} seconds ({expiry})."
                ),
            )
        }
        EmergencyWithdraw { to, .. } => {
            let meta = history_meta(intent, chain, *to);
            let (amount, token) = (meta.amount, meta.token);
            (
                IKuraVault::emergencyWithdrawCall::SIGNATURE,
                tf!(
                    "금고에서 {amount} {token} 을(를) {to} 로 긴급 회수합니다.",
                    "Emergency-withdraw {amount} {token} from the vault to {to}."
                ),
            )
        }
        CreateVault { .. } | Deposit { .. } | Pull { .. } => return Err(SimError::INVALID_TX),
    };
    let raw = intent.raw_abi(chain);
    Ok(VaultCalldata {
        chain_id: chain.chain_id,
        to: vault.to_string(),
        value: "0".into(),
        data: hex::encode_prefixed(abi::encode_with_suffix(raw.clone())),
        raw_calldata: hex::encode_prefixed(raw),
        function_signature,
        onchain_owner: owner.to_string(),
        summary,
    })
}

#[tauri::command]
pub(crate) async fn build_vault_owner_calldata(
    action: VaultOwnerAction,
    vault_address: Option<String>,
    chain_id: u64,
) -> Result<VaultCalldata, String> {
    if FINANCE_GATE.seal_blocked() {
        return Err(BLOCKED.into());
    }
    let settings = checked_settings()?;
    ensure_target(settings.chain_id, chain_id, None)?;
    let chain = active_chain();
    let factory = chain
        .vault_factory
        .ok_or_else(|| sim_message(SimError::failed("VAULT_UNAVAILABLE")))?;
    let vault = match vault_address {
        Some(v) => v,
        None => {
            let record = storage::load_record(&current_root_owner()?, chain_id)?
                .ok_or_else(|| sim_message(SimError::failed("VAULT_NOT_CONNECTED")))?;
            if record.factory()? != factory {
                return Err(sim_message(SimError::mismatch("FACTORY_MISMATCH")));
            }
            record.vault()?.to_string()
        }
    };
    let intent =
        NormalizedVaultIntent::parse(&action.with_vault(vault), chain).map_err(sim_message)?;
    let vault = intent.target(chain, Address::ZERO);
    let raw = intent.raw_abi(chain);
    let owner = pinned(&rpc_url(&settings, chain), chain, |at| {
        let intent = intent.clone();
        let calldata = abi::encode_with_suffix(raw.clone());
        async move {
            // 소유자·정지 상태·회수 자산을 한 묶음으로 읽되 오류는 소유자 → 정지 → 자산 순서로 낸다.
            let mut calls = vault_header_calls(factory, vault);
            calls.push(call3(vault, IKuraVault::pausedCall {}));
            let (res, asset_ok) = match intent {
                NormalizedVaultIntent::EmergencyWithdraw { asset, amount, .. } => {
                    batch_with_asset(&at, chain, vault, calls, asset, amount).await?
                }
                _ => (vault_batch(&at, chain, vault, calls).await?, Ok(())),
            };
            let owner = decode_vault_header(chain, &res[..4])?;
            let paused = decode_call::<IKuraVault::pausedCall>(&res[4])?;
            match intent {
                NormalizedVaultIntent::Pause { .. } if paused => {
                    return Err(bad("ALREADY_PAUSED"));
                }
                NormalizedVaultIntent::Unpause { .. } if !paused => {
                    return Err(bad("NOT_PAUSED"));
                }
                _ => asset_ok?,
            }
            // 소유자 주체로 실제 콜데이터(ERC-8021 포함)를 사전 시뮬레이션해 리버트될 콜데이터를 차단한다.
            let mut tx = TransactionRequest::default()
                .from(owner)
                .to(vault)
                .value(U256::ZERO)
                .input(calldata.into());
            tx.chain_id = Some(chain.chain_id);
            if let Err(data) = at.call_or_revert(&tx).await? {
                let code = abi::decode_revert_error(&data).map_or("EXECUTION_FAILED", |e| e.0);
                return Err(bad(code));
            }
            Ok(owner)
        }
    })
    .await
    .map_err(sim_message)?;
    encode_owner_calldata(&intent, chain, owner).map_err(sim_message)
}
