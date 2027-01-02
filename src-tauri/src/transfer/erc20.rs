// 홈에 등록한 ERC-20 토큰의 수동 송금. 기호가 아니라 계약 주소로 토큰을 고르고 자릿수는 등록 목록을 따른다.
// 가격을 몰라 금액 한도를 걸 수 없으므로 AI 승인·자율 결제 경로에서는 부르지 않는다.
use super::{
    broadcast, parse_to_addr,
    prepare::{prepare_and_simulate, Asset, Intent},
    send::{ManualSend, SendAsset},
    settle_broadcast, Journal, ManualSendError, SendError,
};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::{FinanceOp, FinancePermit};
use crate::seal::gate::VerifiedPolicy;
use crate::simulate::{validate_payment, SimError};
use crate::tokens::{registered, Token};
use alloy::primitives::{Address, U256};
use alloy::signers::local::PrivateKeySigner;
use zeroize::Zeroizing;

/// 부호·지수·자릿수 초과·U256 초과를 모두 거절하고 최소 단위로 바꾼다.
fn parse_units_exact(raw: &str, decimals: u8) -> Option<U256> {
    let raw = raw.trim();
    let width = usize::from(decimals);
    let (int, frac) = raw.split_once('.').unwrap_or((raw, ""));
    if (int.is_empty() && frac.is_empty())
        || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    // 끝의 0은 값을 바꾸지 않으므로 화면 입력 검사와 똑같이 자릿수에서 뺀다.
    let frac = frac.trim_end_matches('0');
    if frac.len() > width {
        return None;
    }
    U256::from_str_radix(&format!("{int}{frac:0<width$}"), 10).ok()
}

/// 최소 단위를 끝의 0 없는 십진 문자열로 바꾼다.
pub(crate) fn units_text(amount: U256, decimals: u8) -> String {
    let scale = usize::from(decimals);
    let digits = format!("{:0>width$}", amount.to_string(), width = scale + 1);
    let (int, frac) = digits.split_at(digits.len() - scale);
    match frac.trim_end_matches('0') {
        "" => int.to_string(),
        frac => format!("{int}.{frac}"),
    }
}

/// 토큰 계약 자신에게 보낸 토큰은 되찾을 수 없으므로 받는 주소로 쓰지 않는다.
pub(crate) fn check_contract(
    chain: ChainConfig,
    contract: Address,
    from: Address,
    to: Address,
) -> Result<(), SimError> {
    if contract.is_zero() || contract == chain.usdc_address || contract == from {
        return Err(SimError::failed("INVALID_PAYMENT"));
    }
    if contract == to {
        return Err(SimError::failed("TOKEN_RECIPIENT"));
    }
    Ok(())
}

impl Intent {
    pub(crate) fn erc20(
        chain: ChainConfig,
        from: Address,
        token: &Token,
        to: &str,
        amount: &str,
    ) -> Result<Self, SimError> {
        let invalid = SimError::failed("INVALID_PAYMENT");
        let contract = token.contract()?;
        let to = parse_to_addr(to).map_err(|_| invalid)?;
        let amount = parse_units_exact(amount, token.decimals).ok_or(invalid)?;
        validate_payment(from, to, amount)?;
        check_contract(chain, contract, from, to)?;
        Ok(Self {
            asset: Asset::Erc20 {
                contract,
                decimals: token.decimals,
            },
            from,
            to,
            amount,
        })
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn send_erc20(
    password: String,
    token_address: String,
    to: String,
    amount: String,
    chain_id: u64,
    account: u32,
    review_id: Option<String>,
    address_confirmed: Option<bool>,
    max_fee_wei: Option<String>,
) -> Result<String, ManualSendError> {
    ManualSend {
        asset: SendAsset::Registered(token_address),
        to,
        amount,
        chain_id,
        account,
        review_id,
        address_confirmed,
        max_fee_wei,
    }
    .run(Zeroizing::new(password))
    .await
}

pub(super) async fn do_send_erc20(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    signer: &PrivateKeySigner,
    token: &Token,
    to: &str,
    amount: &str,
    max_fee_wei: U256,
) -> Result<String, SendError> {
    if permit.op() != FinanceOp::ManualSend {
        return Err(SimError::failed("INVALID_PAYMENT").into());
    }
    let chain = active_chain();
    let intent = Intent::erc20(chain, signer.address(), token, to, amount)?;
    policy.validate_payment(permit, None)?;
    let checked = prepare_and_simulate(policy, chain, intent, false, Some(max_fee_wei)).await?;
    if checked.onchain_symbol.as_deref() != Some(token.symbol.as_str()) {
        return Err(SimError::mismatch("TOKEN_SYMBOL").into());
    }
    policy.validate_payment(permit, None)?;
    // 검사하는 동안 목록에서 지우거나 바꾼 토큰은 서명하지 않는다.
    if registered(chain, &token.address)? != *token {
        return Err("REVIEW_CHANGED".into());
    }
    let amount = units_text(intent.amount, token.decimals);
    let journal = Journal::for_token(signer.address(), token, to, amount);
    let sent = Box::pin(broadcast(permit, policy, signer, checked, &journal, None)).await;
    settle_broadcast(sent, &journal).await
}

#[cfg(test)]
#[path = "erc20_tests.rs"]
mod tests;
