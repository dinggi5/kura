// 비수탁 온체인 금고(KuraVault) 조회·연결·충전·회수 파이프라인.
// 서명 전 검증은 송금과 같은 블록 고정 스냅샷과 미리보기 토큰을 거치고, 키는 이 프로세스 안에서만 쓴다.
mod abi;
mod calldata;
mod execute;
mod intent;
mod prepare;
mod query;
mod review;
mod state;
mod storage;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod tests;

pub(crate) use calldata::*;
pub(crate) use execute::*;
pub(crate) use query::*;
#[cfg(test)]
pub(crate) use review::clear_preview_tokens_for_dir;
pub(crate) use storage::connected_address;

use crate::simulate::{SimError, SimulationStatus};
use serde::{Deserialize, Serialize};

const CHANGED: &str = "REVIEW_CHANGED";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VaultRole {
    OwnerAndSpender,
    OwnerOnly,
    SpenderOnly,
    WatchOnly,
}

impl VaultRole {
    fn of(is_owner: bool, is_spender: bool) -> Self {
        match (is_owner, is_spender) {
            (true, true) => Self::OwnerAndSpender,
            (true, false) => Self::OwnerOnly,
            (false, true) => Self::SpenderOnly,
            (false, false) => Self::WatchOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct VaultPolicyInput {
    pub spender: String,
    pub destination: String,
    pub per_tx_limit_usdc: String,
    pub period_limit_usdc: String,
    pub period_duration_secs: u64,
    /// None 은 무기한(`u64::MAX`). 0 은 온체인에서 즉시 만료이므로 거부한다.
    pub valid_until: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultPolicyView {
    pub spender: String,
    pub destination: String,
    pub per_tx_limit_usdc: String,
    pub period_limit_usdc: String,
    pub per_tx_limit_units: String,
    pub period_limit_units: String,
    pub period_duration_secs: u64,
    pub valid_until: Option<u64>,
    pub is_unlimited_expiry: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultOnchainState {
    pub address: String,
    pub factory: String,
    pub token: String,
    pub owner: String,
    pub pending_owner: Option<String>,
    pub paused: bool,
    pub balance_usdc: String,
    pub balance_units: String,
    pub policy: VaultPolicyView,
    pub period_spent_usdc: String,
    pub period_spent_units: String,
    pub period_end: u64,
    pub remaining_in_period_usdc: String,
    pub remaining_in_period_units: String,
    pub max_pullable_usdc: String,
    pub max_pullable_units: String,
    pub role: VaultRole,
    pub is_owner: bool,
    pub is_spender: bool,
    pub is_external_owner: bool,
    pub owner_account_index: Option<u32>,
    pub block_number: String,
    pub block_timestamp: u64,
    pub connected_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultPendingDeploy {
    pub address: String,
    pub factory: String,
    pub tx_hash: String,
    pub connected_at: u64,
    pub failed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultStatus {
    pub connected: bool,
    pub chain_id: u64,
    pub factory_available: bool,
    pub factory_address: Option<String>,
    pub vault: Option<VaultOnchainState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_deploy: Option<VaultPendingDeploy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum WithdrawAsset {
    Usdc,
    Eth,
    Erc20 { token_address: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum VaultAction {
    CreateVault {
        owner: String,
        policy: VaultPolicyInput,
        salt: String,
    },
    Deposit {
        vault: String,
        amount_usdc: String,
    },
    Pull {
        vault: String,
        amount_usdc: String,
    },
    SetPolicy {
        vault: String,
        policy: VaultPolicyInput,
    },
    Pause {
        vault: String,
    },
    Unpause {
        vault: String,
    },
    EmergencyWithdraw {
        vault: String,
        asset: WithdrawAsset,
        to: String,
        amount: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum VaultOwnerAction {
    Pause,
    Unpause,
    SetPolicy {
        policy: VaultPolicyInput,
    },
    EmergencyWithdraw {
        asset: WithdrawAsset,
        to: String,
        amount: String,
    },
}

impl VaultAction {
    fn kind(&self) -> &'static str {
        match self {
            Self::CreateVault { .. } => "create_vault",
            Self::Deposit { .. } => "deposit",
            Self::Pull { .. } => "pull",
            Self::SetPolicy { .. } => "set_policy",
            Self::Pause { .. } => "pause",
            Self::Unpause { .. } => "unpause",
            Self::EmergencyWithdraw { .. } => "emergency_withdraw",
        }
    }
}

impl VaultOwnerAction {
    fn with_vault(self, vault: String) -> VaultAction {
        match self {
            Self::Pause => VaultAction::Pause { vault },
            Self::Unpause => VaultAction::Unpause { vault },
            Self::SetPolicy { policy } => VaultAction::SetPolicy { vault, policy },
            Self::EmergencyWithdraw { asset, to, amount } => VaultAction::EmergencyWithdraw {
                vault,
                asset,
                to,
                amount,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultPreview {
    pub status: SimulationStatus,
    pub action_kind: &'static str,
    pub chain_id: u64,
    pub target_contract: String,
    pub vault_address: String,
    pub recipient: String,
    pub onchain_owner: String,
    pub is_external_owner: bool,
    pub block_number: String,
    pub block_hash: String,
    pub block_timestamp: u64,
    pub checked_at: u64,
    pub gas_estimate: Option<String>,
    pub estimated_fee_wei: Option<String>,
    pub fee_ceiling_wei: Option<String>,
    pub review_id: Option<String>,
    pub error_code: Option<&'static str>,
    pub detail: Option<String>,
}

impl VaultPreview {
    fn blocked(err: SimError, action_kind: &'static str, chain_id: u64) -> Self {
        Self {
            status: err.status,
            action_kind,
            chain_id,
            target_contract: String::new(),
            vault_address: String::new(),
            recipient: String::new(),
            onchain_owner: String::new(),
            is_external_owner: false,
            block_number: String::new(),
            block_hash: String::new(),
            block_timestamp: 0,
            checked_at: crate::store::now_secs(),
            gas_estimate: None,
            estimated_fee_wei: None,
            fee_ceiling_wei: None,
            review_id: None,
            error_code: Some(err.code),
            detail: Some(detail(err)),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultExecResult {
    pub tx_hash: String,
    pub vault_address: String,
    pub action_kind: &'static str,
    pub saved: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultCalldata {
    pub chain_id: u64,
    pub to: String,
    pub value: String,
    pub data: String,
    pub raw_calldata: String,
    pub function_signature: &'static str,
    pub onchain_owner: String,
    pub summary: String,
}

/// 금고 고정 코드는 금고 문구로, 나머지는 공용 시뮬레이션 문구로 바꾼다(RPC 원문 미포함).
fn detail(err: SimError) -> String {
    abi::error_detail(err.code)
        .unwrap_or_else(|| err.detail())
        .to_string()
}

fn sim_message(err: SimError) -> String {
    format!("SIMULATION_BLOCKED: {} ({})", detail(err), err.code)
}

/// 화면을 연 뒤 네트워크·계정이 바뀌었으면 아무것도 하지 않는다.
fn ensure_target(settings_chain: u64, chain_id: u64, account: Option<u32>) -> Result<(), String> {
    let chain = crate::chain::active_chain().chain_id;
    if settings_chain != chain_id || chain != chain_id {
        return Err(CHANGED.into());
    }
    if account.is_some_and(|a| a != crate::wallet::active_account_index()) {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// 금고 소유자 판정에 쓰는 계정 목록. 계정 목록 인증이 없으면 계정 0 만 인정한다.
fn verified_accounts() -> Result<Vec<crate::wallet::Account>, String> {
    let w = crate::wallet::read_encrypted()?;
    let accounts = w.accounts();
    if w.accounts_verified() && crate::seal::diff::accounts_seal_verified(&w) {
        return Ok(accounts);
    }
    Ok(accounts.into_iter().filter(|a| a.index == 0).collect())
}

/// USDC 6자리 단위를 끝의 0 없는 십진 문자열로 바꾼다.
fn units_text(units: alloy::primitives::U256, decimals: u8) -> String {
    let text = alloy::primitives::utils::format_units(units, decimals).unwrap_or_default();
    match text.split_once('.') {
        Some((int, frac)) => {
            let frac = frac.trim_end_matches('0');
            if frac.is_empty() {
                int.to_string()
            } else {
                format!("{int}.{frac}")
            }
        }
        None => text,
    }
}
