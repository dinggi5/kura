// JSON 튜플로 필드 경계를 고정한다. 임대 갱신과 표시용 경과 시간은 검토 내용을 바꾸지 않는다.
use super::risk::{Risk, RiskReport, UnverifiedField};
use super::PaymentRequest;
use crate::finance::FINANCE_GATE;
use crate::history::corpus::GuardScope;
use crate::similar::SimilarCheck;
use alloy::primitives::{hex, keccak256};
use serde::Serialize;

fn digest(fields: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&fields).expect("review fields are JSON primitives");
    hex::encode(keccak256(bytes))
}

pub(crate) fn request_digest(req: &PaymentRequest) -> String {
    digest((
        &req.id,
        &req.kind,
        req.chain_id,
        req.account,
        &req.from,
        &req.token,
        &req.to,
        &req.amount,
        &req.memo,
        &req.resource,
        req.created,
        req.result_protocol,
        req.taint.taint_checked,
        &req.taint.tainted_from,
    ))
}

pub(crate) fn requests_match(a: &PaymentRequest, b: &PaymentRequest) -> bool {
    request_digest(a) == request_digest(b)
}

pub(crate) fn same_pending(a: &PaymentRequest, b: &PaymentRequest) -> bool {
    a.lease == b.lease && a.agent == b.agent && requests_match(a, b)
}

pub(crate) fn compute_review_id(
    request_digest: &str,
    wallet_epoch: u64,
    policy_epoch: u64,
    scope: &GuardScope,
    normalized_to: &str,
    risks: &[Risk],
    evidence: &[String],
) -> String {
    let mut stable = risks.to_vec();
    for risk in &mut stable {
        if let Risk::Repeat { secs } | Risk::AmountChanged { secs, .. } = risk {
            *secs = 0;
        }
    }
    let fingerprint = digest((stable, evidence));
    digest((
        "kura-review-v1",
        request_digest,
        policy_epoch,
        wallet_epoch,
        scope.chain_id,
        scope.account,
        &scope.root_owner,
        &scope.sender,
        normalized_to,
        fingerprint,
    ))
}

pub(crate) fn address_review_id(
    scope: &GuardScope,
    to: &str,
    findings: &crate::similar::Findings,
) -> String {
    digest((
        "kura-address-review-v1",
        FINANCE_GATE.wallet_epoch(),
        scope.chain_id,
        scope.account,
        &scope.root_owner,
        &scope.sender,
        to,
        &findings.matches,
        findings.trusted_error,
        findings.corpus_error,
        &findings.evidence,
    ))
}

#[cfg(test)]
pub(crate) fn compute_send_review_id(
    chain_id: u64,
    account: u32,
    token: &str,
    normalized_to: &str,
    amount: &str,
    similar_check: &SimilarCheck,
) -> String {
    digest((
        "kura-send-review-v1",
        FINANCE_GATE.wallet_epoch(),
        chain_id,
        account,
        token,
        normalized_to,
        amount,
        &similar_check.review_id,
        &similar_check.matches,
        similar_check.unreadable,
    ))
}

fn verify(
    current: &str,
    expected: Option<&str>,
    needs_confirmation: bool,
    confirmed: Option<bool>,
) -> Result<(), String> {
    if expected != Some(current) {
        return Err("REVIEW_CHANGED".into());
    }
    if needs_confirmation && confirmed != Some(true) {
        return Err("ADDRESS_CONFIRMATION_REQUIRED".into());
    }
    Ok(())
}

/// 호출자가 승인 직전에 다시 평가한 보고서만 사용한다.
pub(crate) fn verify_payment_review(
    report: &RiskReport,
    review_id: Option<&str>,
    address_confirmed: Option<bool>,
) -> Result<(), String> {
    let confirm = report.risks.iter().any(|r| {
        matches!(
            r,
            Risk::SimilarAddress { .. }
                | Risk::Unverified {
                    what: UnverifiedField::Trusted | UnverifiedField::Corpus
                }
        )
    });
    verify(&report.review_id, review_id, confirm, address_confirmed)
}

/// 보내기 화면에서 받은 검토 ID와 현재 주소 검사 결과를 대조한다.
pub(crate) fn verify_send_review(
    current: &str,
    check: &SimilarCheck,
    review_id: Option<&str>,
    address_confirmed: Option<bool>,
) -> Result<(), String> {
    if review_id.is_some_and(|id| id != current) {
        return Err("REVIEW_CHANGED".into());
    }
    if (check.unreadable || !check.matches.is_empty()) && address_confirmed != Some(true) {
        return Err("ADDRESS_CONFIRMATION_REQUIRED".into());
    }
    Ok(())
}
