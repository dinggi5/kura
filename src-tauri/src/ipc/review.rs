// JSON 튜플로 필드 경계를 고정한다. 임대 갱신과 표시용 경과 시간은 검토 내용을 바꾸지 않는다.
use super::risk::{Risk, RiskReport, UnverifiedField};
use super::PaymentRequest;
use crate::finance::FINANCE_GATE;
use crate::history::corpus::GuardScope;
use crate::similar::SimilarCheck;
use alloy::primitives::{hex, keccak256, U256};
use rand::{rngs::OsRng, RngCore};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub(crate) const PREVIEW_TTL: Duration = Duration::from_secs(30);
const MAX_PREVIEW_TOKENS: usize = 64;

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
        &req.agent,
        &req.resource,
        req.created,
        req.result_protocol,
        req.taint.taint_checked,
        &req.taint.tainted_from,
        req.headless_auto_only,
    ))
}

pub(crate) fn requests_match(a: &PaymentRequest, b: &PaymentRequest) -> bool {
    request_digest(a) == request_digest(b)
}

/// 프로젝트 이름과 에이전트 서명은 예산 판정을 바꾸므로 같은 요청인지 볼 때 함께 비교한다.
pub(crate) fn same_pending(a: &PaymentRequest, b: &PaymentRequest) -> bool {
    a.lease == b.lease
        && a.agent == b.agent
        && a.project == b.project
        && a.agent_sig == b.agent_sig
        && a.headless_auto_only == b.headless_auto_only
        && requests_match(a, b)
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

#[derive(Clone, Debug)]
pub(crate) struct SendToken {
    pub chain_id: u64,
    pub account: u32,
    pub token: String,
    pub normalized_to: String,
    pub amount: String,
    pub address_review_id: String,
    pub fee_ceiling_wei: U256,
    pub policy_epoch: u64,
    pub wallet_epoch: u64,
    pub issued_at: Instant,
}

#[derive(Clone, Debug)]
pub(crate) struct PaymentToken {
    pub request_digest: String,
    pub chain_id: u64,
    pub account: u32,
    pub fee_ceiling_wei: U256,
    pub policy_epoch: u64,
    pub wallet_epoch: u64,
    pub issued_at: Instant,
}

#[derive(Clone, Debug)]
enum PreviewToken {
    Send(SendToken),
    Payment(PaymentToken),
}

impl PreviewToken {
    fn issued_at(&self) -> Instant {
        match self {
            Self::Send(t) => t.issued_at,
            Self::Payment(t) => t.issued_at,
        }
    }
}

pub(crate) struct SendTokenExpect<'a> {
    pub chain_id: u64,
    pub account: u32,
    pub token: &'a str,
    pub normalized_to: &'a str,
    pub amount: &'a str,
    pub max_fee_wei: U256,
    pub policy_epoch: u64,
    pub wallet_epoch: u64,
}

pub(crate) struct PaymentTokenExpect<'a> {
    pub request_digest: &'a str,
    pub chain_id: u64,
    pub account: u32,
    pub max_fee_wei: U256,
    pub policy_epoch: u64,
    pub wallet_epoch: u64,
}

static PREVIEW_TOKENS: LazyLock<Mutex<VecDeque<(String, PreviewToken)>>> =
    LazyLock::new(Default::default);

fn mint_token_id() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn prune_tokens(entries: &mut VecDeque<(String, PreviewToken)>, now: Instant) {
    entries.retain(|(_, tok)| now.saturating_duration_since(tok.issued_at()) <= PREVIEW_TTL);
}

fn insert_token(token: PreviewToken, now: Instant) -> String {
    let id = mint_token_id();
    let mut entries = PREVIEW_TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    prune_tokens(&mut entries, now);
    while entries.len() >= MAX_PREVIEW_TOKENS {
        entries.pop_front();
    }
    entries.push_back((id.clone(), token));
    id
}

pub(crate) fn issue_send_token(token: SendToken) -> String {
    insert_token(PreviewToken::Send(token), Instant::now())
}

pub(crate) fn issue_payment_token(token: PaymentToken) -> String {
    insert_token(PreviewToken::Payment(token), Instant::now())
}

pub(crate) fn consume_preview_token(token_id: &str) {
    let mut entries = PREVIEW_TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    entries.retain(|(id, _)| id != token_id);
}

#[cfg(test)]
pub(crate) fn clear_preview_tokens() {
    PREVIEW_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

#[cfg(test)]
pub(crate) fn preview_token_count() -> usize {
    PREVIEW_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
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

/// 미리보기 단계에서 발급한 송금 토큰과 현재 주소 검사·수수료 상한·정책 세대를 대조한다.
pub(crate) fn verify_send_token(
    token_id: Option<&str>,
    expect: &SendTokenExpect<'_>,
    check: &SimilarCheck,
    address_confirmed: Option<bool>,
) -> Result<U256, String> {
    let id = token_id.ok_or("REVIEW_CHANGED")?;
    let fee = {
        let mut entries = PREVIEW_TOKENS.lock().unwrap_or_else(|e| e.into_inner());
        prune_tokens(&mut entries, Instant::now());
        let Some((_, PreviewToken::Send(tok))) = entries.iter().find(|(k, _)| k == id) else {
            return Err("REVIEW_CHANGED".into());
        };
        if tok.chain_id != expect.chain_id
            || tok.account != expect.account
            || tok.token != expect.token
            || tok.normalized_to != expect.normalized_to
            || tok.amount != expect.amount
            || tok.address_review_id != check.review_id
            || tok.fee_ceiling_wei != expect.max_fee_wei
            || tok.policy_epoch != expect.policy_epoch
            || tok.wallet_epoch != expect.wallet_epoch
        {
            return Err("REVIEW_CHANGED".into());
        }
        tok.fee_ceiling_wei
    };
    if (check.unreadable || !check.matches.is_empty()) && address_confirmed != Some(true) {
        return Err("ADDRESS_CONFIRMATION_REQUIRED".into());
    }
    Ok(fee)
}

/// 미리보기 단계에서 발급한 결제 승인 토큰과 요청 해시·수수료 상한·정책 세대를 대조한다.
pub(crate) fn verify_payment_token(
    token_id: Option<&str>,
    expect: &PaymentTokenExpect<'_>,
) -> Result<U256, String> {
    let id = token_id.ok_or("REVIEW_CHANGED")?;
    let mut entries = PREVIEW_TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    prune_tokens(&mut entries, Instant::now());
    let Some((_, PreviewToken::Payment(tok))) = entries.iter().find(|(k, _)| k == id) else {
        return Err("REVIEW_CHANGED".into());
    };
    if tok.request_digest != expect.request_digest
        || tok.chain_id != expect.chain_id
        || tok.account != expect.account
        || tok.fee_ceiling_wei != expect.max_fee_wei
        || tok.policy_epoch != expect.policy_epoch
        || tok.wallet_epoch != expect.wallet_epoch
    {
        return Err("REVIEW_CHANGED".into());
    }
    Ok(tok.fee_ceiling_wei)
}
