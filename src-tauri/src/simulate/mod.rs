// RPC로 확인한 상태와 산술로 추정한 변화량을 구분한다.
pub(crate) mod authorization;
mod erc20;
mod eval;
pub(crate) mod fees;
pub(crate) mod multicall;
pub(crate) mod preview;
pub(crate) mod rpc;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod transfer;

use crate::chain::{chain_by_id, ChainConfig};
use crate::i18n::ts;
use crate::store::now_secs;
use alloy::primitives::{Address, U256};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SimulationStatus {
    Ok,
    Failed,
    Mismatch,
    Unavailable,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BalanceChange {
    pub role: &'static str,
    pub token: String,
    pub before: String,
    pub after: String,
    pub delta: String,
    pub decimals: u8,
    pub estimated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SimulationPreview {
    pub status: SimulationStatus,
    pub evidence: &'static str,
    pub block_number: String,
    pub block_hash: String,
    pub block_timestamp: u64,
    pub checked_at: u64,
    pub changes: Vec<BalanceChange>,
    pub gas_estimate: Option<String>,
    pub estimated_fee_wei: Option<String>,
    pub fee_ceiling_wei: Option<String>,
    pub review_id: Option<String>,
    pub error_code: Option<&'static str>,
    pub detail: Option<String>,
}

impl SimulationPreview {
    fn success(
        head: &rpc::BlockHead,
        changes: Vec<BalanceChange>,
        fees: Option<fees::Fees>,
    ) -> Self {
        Self {
            status: SimulationStatus::Ok,
            evidence: if fees.is_some() {
                "rpc_simulated"
            } else {
                "precheck"
            },
            block_number: head.number.to_string(),
            block_hash: head.hash.to_string(),
            block_timestamp: head.timestamp,
            checked_at: now_secs(),
            changes,
            gas_estimate: fees.map(|f| f.gas_estimate.to_string()),
            estimated_fee_wei: Some(fees.map_or(U256::ZERO, |f| f.estimated).to_string()),
            fee_ceiling_wei: Some(fees.map_or(U256::ZERO, |f| f.ceiling).to_string()),
            review_id: None,
            error_code: None,
            detail: None,
        }
    }

    fn blocked(err: SimError, x402: bool) -> Self {
        Self {
            status: err.status,
            evidence: if x402 { "precheck" } else { "rpc_simulated" },
            block_number: String::new(),
            block_hash: String::new(),
            block_timestamp: 0,
            checked_at: now_secs(),
            changes: vec![],
            gas_estimate: None,
            estimated_fee_wei: None,
            fee_ceiling_wei: None,
            review_id: None,
            error_code: Some(err.code),
            detail: Some(err.detail().into()),
        }
    }
}

// RPC 오류 원문에는 URL·호출 인자가 들어갈 수 있어 고정된 코드만 전달한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SimError {
    pub status: SimulationStatus,
    pub code: &'static str,
}

impl SimError {
    pub(crate) const fn failed(code: &'static str) -> Self {
        Self {
            status: SimulationStatus::Failed,
            code,
        }
    }
    pub(crate) const fn mismatch(code: &'static str) -> Self {
        Self {
            status: SimulationStatus::Mismatch,
            code,
        }
    }
    pub(crate) const fn unavailable(code: &'static str) -> Self {
        Self {
            status: SimulationStatus::Unavailable,
            code,
        }
    }
    pub(crate) const OVERFLOW: Self = Self::failed("OVERFLOW");
    pub(crate) const INVALID_TX: Self = Self::mismatch("INVALID_TRANSACTION");

    pub(crate) fn detail(self) -> &'static str {
        match self.code {
            "CHAIN_ID" => ts!(
                "RPC와 선택한 네트워크가 다릅니다.",
                "The RPC network differs from the selected network."
            ),
            "ETH_BALANCE" => ts!(
                "수수료를 포함한 ETH 잔액이 부족합니다.",
                "Not enough ETH to cover the payment and fees."
            ),
            "USDC_BALANCE" => ts!("USDC 잔액이 부족합니다.", "Not enough USDC."),
            "INVALID_PAYMENT" => ts!(
                "보내는 주소와 받는 주소, 금액을 확인하십시오.",
                "Check the sender, recipient and amount."
            ),
            "TOKEN_BALANCE" => ts!("토큰 잔액이 부족합니다.", "Not enough of this token."),
            "TOKEN_RECIPIENT" => ts!(
                "토큰 계약 주소로는 보낼 수 없습니다.",
                "You can't send a token to its own contract."
            ),
            "TOKEN_UNREGISTERED" => ts!(
                "홈에 추가한 토큰만 보낼 수 있습니다.",
                "You can only send tokens added on Home."
            ),
            "TOKEN_DECIMALS" => ts!(
                "토큰의 소수 자릿수가 추가할 때와 다릅니다. 홈에서 지우고 다시 추가하십시오.",
                "The token's decimals changed since you added it. Remove it from Home and add it again."
            ),
            "TOKEN_SYMBOL" => ts!(
                "토큰 기호가 추가할 때와 다릅니다. 홈에서 지우고 다시 추가하십시오.",
                "The token's symbol changed since you added it. Remove it from Home and add it again."
            ),
            "TOKEN_CODE" | "TOKEN_STATE" => ts!(
                "이 네트워크에서 토큰 계약을 확인하지 못했습니다.",
                "Couldn't verify the token contract on this network."
            ),
            "TOKEN_TRANSFER" => ts!(
                "토큰 계약이 이 전송을 받아들이지 않습니다.",
                "The token contract doesn't accept this transfer."
            ),
            "PAUSED" | "BLACKLISTED" => ts!(
                "USDC 전송이 제한된 상태입니다.",
                "USDC transfers are restricted."
            ),
            "CONTRACT_RECIPIENT" => ts!(
                "컨트랙트의 ETH 수취액을 확인할 수 없습니다.",
                "Cannot verify how much ETH this contract retains."
            ),
            "MULTICALL_CODE" | "MULTICALL_RESPONSE" | "MULTICALL_FAILED" => ts!(
                "RPC 응답을 검증하지 못했습니다. 네트워크와 RPC 설정을 확인하십시오.",
                "Couldn't verify the RPC response. Check the network and RPC settings."
            ),
            _ if self.status == SimulationStatus::Unavailable => ts!(
                "네트워크 상태를 확인할 수 없습니다. 다시 확인하십시오.",
                "Cannot verify network state. Check again."
            ),
            _ => ts!(
                "서명 전 검증을 통과하지 못했습니다.",
                "The pre-signing check failed."
            ),
        }
    }
}

impl std::fmt::Display for SimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SIMULATION_BLOCKED: {} ({})", self.detail(), self.code)
    }
}

pub(crate) fn validate_payment(from: Address, to: Address, amount: U256) -> Result<(), SimError> {
    if from.is_zero() || to.is_zero() || from == to || amount.is_zero() {
        return Err(SimError::failed("INVALID_PAYMENT"));
    }
    Ok(())
}

fn validate_chain(chain: ChainConfig) -> Result<(), SimError> {
    let official = chain_by_id(chain.chain_id).ok_or(SimError::failed("CHAIN_ID"))?;
    if chain.usdc_address != official.usdc_address
        || chain.usdc_decimals != official.usdc_decimals
        || chain.usdc_eip712_name != official.usdc_eip712_name
        || chain.usdc_eip712_version != official.usdc_eip712_version
        || chain.vault_factory != official.vault_factory
    {
        return Err(SimError::mismatch("USDC_CONFIG"));
    }
    Ok(())
}
