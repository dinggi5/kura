// EIP-3009 인가 원문과 서명은 로컬 검증을 마칠 때까지 공개하지 않는다.
mod sign;
#[cfg(test)]
mod tests;

use crate::{
    chain::active_chain,
    finance::{FinancePermit, FINANCE_GATE},
    history::{guard::normalize_resource_url, log_blocked_tagged as record_blocked_tagged, AgentTag},
    i18n::ts,
    ipc::PaymentRequest,
    limits::{parse_limit_usdc, parse_usdc_nonneg, refund_reservation, reserve_spend},
    lock::is_locked,
    seal::gate::VerifiedPolicy,
    simulate::authorization::{simulate_x402_presign, AuthorizationPrecheck as AuthorizationDraft},
    store::now_secs,
    transfer::parse_to_addr,
};
use alloy::{
    primitives::{B256, U256},
    signers::local::PrivateKeySigner,
};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};

/// x402 결제 페이로드의 EIP-3009 인가 필드.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct X402Authorization {
    pub(crate) from: String,
    pub(crate) to: String,
    /// USDC 최소 단위(6 decimals) 정수 문자열.
    pub(crate) value: String,
    #[serde(rename = "validAfter")]
    pub(crate) valid_after: String,
    #[serde(rename = "validBefore")]
    pub(crate) valid_before: String,
    /// 재생 방지용 32바이트 랜덤 nonce("0x..").
    pub(crate) nonce: String,
}

/// 지갑이 생성하는 x402 결제 페이로드(서명 + 인가).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct X402Payment {
    /// 65바이트 r||s||v 서명("0x..").
    pub(crate) signature: String,
    pub(crate) authorization: X402Authorization,
}

/// x402 인가의 고정 유효 시간(초). `confirm` 모듈이 온체인 만료 판정에 동일한 값을 사용한다.
pub(crate) const DEFAULT_VALID_SECS: u64 = 600;

/// 자율 하루 한도에 걸린 요청은 사람 승인으로 넘기므로 차단 내역을 남기지 않는다.
#[cfg(test)]
pub(crate) fn log_blocked(token: &str, to: &str, amount: &str, e: &str) {
    log_blocked_unless_handoff(token, to, amount, e, None, None);
}

/// 자율 전환(`NEEDS_PASSWORD`)이 아닌 차단만 에이전트·대상 표지와 함께 기록한다.
pub(crate) fn log_blocked_unless_handoff(
    token: &str,
    to: &str,
    amount: &str,
    e: &str,
    target: Option<(&str, &str)>,
    tag: Option<&AgentTag>,
) {
    if e != crate::session::NEEDS_PASSWORD {
        record_blocked_tagged(token, to, amount, e, target, tag);
    }
}

/// 결제 요청(`PaymentRequest`) 기준 차단 내역을 정규화 origin과 에이전트 표지까지 묶어 기록한다.
pub(crate) fn log_request_blocked(req: &PaymentRequest, e: &str, tag: Option<&AgentTag>) {
    let target = (req.kind == crate::policy::KIND_X402)
        .then(|| normalize_resource_url(&req.resource).ok())
        .flatten();
    log_blocked_unless_handoff(
        req.token.trim(),
        req.to.trim(),
        req.amount.trim(),
        e,
        target.as_ref().map(|(o, h)| (o.as_str(), h.as_str())),
        tag,
    );
}

fn random_nonce() -> B256 {
    let mut nonce_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut nonce_bytes);
    B256::from(nonce_bytes)
}

pub(crate) fn validate_release(
    permit: &FinancePermit<'_>,
    require_session: bool,
) -> Result<(), String> {
    crate::seal::gate::session_settings()?;
    if is_locked() {
        return Err(crate::finance::GateError::EmergencyLocked.user_message());
    }
    FINANCE_GATE
        .validate_before_commit(permit, require_session)
        .map_err(|e| e.user_message())
}

#[cfg(test)]
pub(crate) async fn do_sign_x402(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    signer: &PrivateKeySigner,
    req: &PaymentRequest,
) -> Result<X402Payment, String> {
    do_sign_x402_tagged(permit, policy, signer, req, None, None).await
}

/// 서명 기록에 등록 에이전트 표지(`tag`)를 함께 남긴다.
/// `auto_daily`는 세션 자율 승인일 때만 넘기는 자율 하루 한도(최소 단위)다.
pub(crate) async fn do_sign_x402_tagged(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    signer: &PrivateKeySigner,
    req: &PaymentRequest,
    tag: Option<&AgentTag>,
    auto_daily: Option<U256>,
) -> Result<X402Payment, String> {
    if req.kind != crate::policy::KIND_X402 || req.token != "USDC" {
        return Err("SIMULATION_BLOCKED: INVALID_PAYMENT".into());
    }
    let (origin, target_hash) = normalize_resource_url(&req.resource)?;
    let chain = active_chain();
    let dec = chain.usdc_decimals;
    let to = req.to.trim();
    let value = parse_usdc_nonneg(req.amount.trim(), dec)?;
    let amt_norm = crate::transfer::units_text(value, dec);
    let amt = amt_norm.as_str();
    let now = now_secs();
    let draft = AuthorizationDraft {
        from: signer.address(),
        to: parse_to_addr(to)?,
        value,
        valid_after: U256::ZERO,
        valid_before: U256::from(now.saturating_add(DEFAULT_VALID_SECS)),
        nonce: random_nonce(),
    };
    let single = parse_limit_usdc(&policy.limits.single_usdc, dec, chain.testnet)?;
    let daily = parse_limit_usdc(&policy.limits.daily_usdc, dec, chain.testnet)?;
    policy.validate_payment(permit, Some(req))?;
    Box::pin(simulate_x402_presign(&policy.rpc_url, chain, &draft, now))
        .await
        .map_err(|e| e.to_string())?;
    policy.validate_payment(permit, Some(req))?;
    let blocked_tag = tag.map(AgentTag::without_mandate);
    let reservation = reserve_spend(
        permit,
        &policy.owner,
        "USDC",
        value,
        single,
        daily,
        dec,
        auto_daily,
    )
    .await
    .inspect_err(|e| {
        log_blocked_unless_handoff(
            "USDC",
            to,
            amt,
            e,
            Some((&origin, &target_hash)),
            blocked_tag.as_ref(),
        )
    })?;
    let signed = (|| {
        policy.validate_payment(permit, Some(req))?;
        let bytes = sign::sign(signer, &draft)?;
        policy.validate_payment(permit, Some(req))?;
        Ok::<_, String>(bytes)
    })();
    let bytes = match signed {
        Ok(bytes) => bytes,
        Err(e) => {
            match refund_reservation(&reservation).await {
                Ok(_) => record_blocked_tagged(
                    "USDC",
                    to,
                    amt,
                    &e,
                    Some((&origin, &target_hash)),
                    blocked_tag.as_ref(),
                ),
                Err(_) => crate::history::log_refund_pending_tagged(
                    &draft.from.to_string(),
                    "USDC",
                    to,
                    amt,
                    "X402_FAILED",
                    &reservation,
                    tag,
                ),
            }
            return Err(e);
        }
    };

    // 디스크에 기록이 남으면 만료 확인 경로에서만 한도를 환불한다.
    if let Err(row) = crate::history::log_signed_tagged(
        &draft.from.to_string(),
        "USDC",
        to,
        amt,
        &draft.nonce.to_string(),
        &reservation,
        Some((&origin, &target_hash)),
        tag,
    ) {
        if row.is_none() {
            let _ = refund_reservation(&reservation).await;
        }
        return Err(ts!(
            "결제 기록을 저장하지 못해 서명을 보내지 않았습니다. 디스크 공간을 확인하고 다시 시도하십시오.",
            "Couldn't save the payment record, so the signature wasn't sent. Check disk space and try again."
        ).into());
    }
    policy.validate_payment(permit, Some(req))?;
    Ok(sign::payment(&draft, &bytes))
}
