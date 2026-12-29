// IPC Tauri 커맨드 — 대기 요청 폴링, 비밀번호 승인·거부 처리 및 AI 연결 상태 조회.

use super::agent_gate;
use super::approval::{
    approval_in_flight, begin_approval, finish_approval, result_from_send, settled_attempt_result,
    APPROVAL_ARBITER,
};
use super::delivery::{record_terminal_attempt, resolve_request};
use super::watchdog::record_front_poll;
use super::{
    live_request, pending_for_approval, request_account_index, PaymentRequest, PaymentResult,
};
use crate::finance::{FinanceOp, FinancePermit, FINANCE_GATE};
use crate::history::corpus::GuardScope;
use crate::i18n::{tf, ts};
use crate::seal::gate::{checked_settings, VerifiedPolicy};
use crate::store::{data_dir, now_secs};
use crate::wallet::protection::VerifiedSigners;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use zeroize::Zeroizing;

/// 프론트 1초 폴링 커맨드. 유효한 대기 요청을 반환하고 "항상 위" 고정을 동기화한다.
/// `LAST_POLL` 은 실제 승인을 담당하는 팝오버(`main`) 호출 시에만 갱신해,
/// 보조 창 폴링이 잠든 팝오버를 깨어 있는 것으로 오판하게 만드는 것을 막는다.
#[tauri::command]
pub(crate) fn get_pending_request(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Option<PaymentRequest> {
    if window.label() != "main" {
        return live_request();
    }
    record_front_poll();
    // 단일 읽기로 모달 표시와 "항상 위" 고정 기준을 일치시킨다.
    // 창 없이 거절할 요청은 모달에 올리기 전에 끝낸다.
    super::precheck::refuse_outside();
    let pending = live_request();
    crate::tray::set_pinned(&app, pending.is_some());
    pending
}

/// 결제 요청을 비밀번호로 승인해 송금·서명을 실행하고 결과를 기록한다.
/// `project_budget`(USDC 십진)이 있으면 이 프로젝트 전체의 예산을 연다.
/// `trust_seller`가 참이면 결제 성공 뒤 이 판매자(x402는 origin·수취 주소 쌍)를 자율 결제 허용 목록에 넣는다.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn approve_payment(
    id: String,
    password: String,
    review_id: Option<String>,
    address_confirmed: Option<bool>,
    max_fee_wei: Option<String>,
    preview_review_id: Option<String>,
    project_budget: Option<String>,
    trust_seller: Option<bool>,
) -> Result<PaymentResult, String> {
    let review = (review_id, address_confirmed, max_fee_wei, preview_review_id);
    approve_with_budget(id, password, review, project_budget, trust_seller == Some(true)).await
}

type ReviewArgs = (Option<String>, Option<bool>, Option<String>, Option<String>);

/// 비밀번호 오류·잠금·한도 초과 등 확실한 실패 시에는 요청 파일을 유지해 재시도·거부를 허용한다.
pub(crate) async fn approve_with_budget(
    id: String,
    password: String,
    (review_id, address_confirmed, max_fee_wei, preview_review_id): ReviewArgs,
    project_budget: Option<String>,
    trust: bool,
) -> Result<PaymentResult, String> {
    let password = Zeroizing::new(password);
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::ManualApproval)
        .map_err(|e| e.user_message())?;
    let settings = checked_settings()?;
    let req = pending_for_approval(&id)?;
    validate_kind(&req)?;
    let account = request_account_index(&req);
    crate::chain::with_pinned_chain(
        settings.chain_id,
        crate::wallet::with_pinned_account(account, async {
            super::ensure_request_chain(&req)?;
            // 결제 후 허용 목록 추가는 자율 세션을 잠그므로 방금 연 프로젝트 예산이 즉시 닫힌다. 둘은 함께 선택할 수 없다.
            if project_budget.as_deref().is_some_and(|s| !s.trim().is_empty()) && trust {
                return Err(ts!(
                    "프로젝트 예산 열기와 허용 판매자 추가는 함께 선택할 수 없습니다.",
                    "You can't open a project budget and add an allowed seller at the same time."
                )
                .into());
            }
            let agent = agent_gate::context(&req).map_err(|e| e.message())?;
            let mode = agent_gate::human_mode(&req, &agent, project_budget.as_deref())?;
            let scope = GuardScope::active()?;
            let policy_epoch = FINANCE_GATE.policy_epoch();
            let wallet_epoch = FINANCE_GATE.wallet_epoch();
            let report =
                super::risk::assess_with_policy_epoch(&req, &scope, now_secs(), policy_epoch);
            super::review::verify_payment_review(&report, review_id.as_deref(), address_confirmed)?;
            let bound_fee = if req.kind == crate::policy::KIND_TRANSFER {
                let max_fee = crate::transfer::prepare::parse_fee_wei(max_fee_wei.as_deref())?;
                Some(super::review::verify_payment_token(
                    preview_review_id.as_deref(),
                    &super::review::PaymentTokenExpect {
                        request_digest: &report.request_digest,
                        chain_id: settings.chain_id,
                        account,
                        max_fee_wei: max_fee,
                        policy_epoch,
                        wallet_epoch,
                    },
                )?)
            } else {
                None
            };
            // 허용 목록에 넣을 수 없는 요청이면 결제 전에 알려 선택을 바꿀 수 있게 한다.
            if trust {
                crate::trusted::can_trust_request(&req, &report)?;
            }
            let _guard = begin_approval(&permit, &req)?;
            let verified = crate::wallet::unlock_verified(&password).and_then(|keys| {
                let policy = VerifiedPolicy::for_payment(&keys)?;
                Ok((keys, policy))
            });
            drop(password);
            let (keys, policy) = match verified {
                Ok(pair) => pair,
                Err(e) => return finish_approval(&permit, &req, Err(e)),
            };
            let tag = agent.tag(&req);
            let hold = match agent_gate::reserve(&req, &agent, mode).await {
                Ok(hold) => hold,
                Err(e) => {
                    let target = (req.kind == crate::policy::KIND_X402)
                        .then(|| crate::history::guard::normalize_resource_url(&req.resource).ok())
                        .flatten();
                    crate::x402::log_blocked_tagged(
                        req.token.trim(),
                        req.to.trim(),
                        req.amount.trim(),
                        &e,
                        target.as_ref().map(|(o, h)| (o.as_str(), h.as_str())),
                        tag.as_ref(),
                    );
                    return finish_approval(&permit, &req, Err(e));
                }
            };
            let outcome =
                execute_payment(&permit, &req, &keys, &policy, bound_fee, tag.as_ref(), None)
                    .await;
            let link = agent_gate::link_of(&outcome);
            let finished = finish_approval(&permit, &req, outcome);
            agent_gate::settle(hold, link).await;
            let mut result = finished?;
            if let Some(token_id) = preview_review_id.as_deref() {
                super::review::consume_preview_token(token_id);
            }
            if trust && result.status == "approved" {
                crate::trusted::after_payment_explicit(&permit, &policy, &keys, &req);
            }
            result.x402 = None;
            Ok(result)
        }),
    )
    .await
}

pub(super) fn validate_kind(req: &PaymentRequest) -> Result<(), String> {
    use crate::policy::{KIND_TRANSFER, KIND_X402};
    match req.kind.as_str() {
        KIND_X402 if req.token == "USDC" => Ok(()),
        KIND_TRANSFER if matches!(req.token.as_str(), "ETH" | "USDC") => Ok(()),
        KIND_X402 | KIND_TRANSFER => Err(tf!(
            "지원하지 않는 토큰: {}",
            "Unsupported token: {}",
            req.token
        )),
        other => Err(tf!(
            "이 앱이 모르는 결제 방식입니다({other}). 지갑 앱을 최신 버전으로 업데이트해 주십시오.",
            "This app doesn't know that payment kind ({other}). Please update the wallet app."
        )),
    }
}

/// `auto_daily`는 세션 자율 승인에서만 넘긴다(자율 하루 한도를 장부 잠금 안에서 함께 예약).
pub(crate) async fn execute_payment(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
    keys: &VerifiedSigners,
    policy: &VerifiedPolicy,
    max_fee_wei: Option<alloy::primitives::U256>,
    tag: Option<&crate::history::AgentTag>,
    auto_daily: Option<alloy::primitives::U256>,
) -> Result<PaymentResult, String> {
    validate_kind(req)?;
    policy.validate_payment(permit, Some(req))?;
    if req.kind == crate::policy::KIND_X402 {
        let payment =
            crate::x402::do_sign_x402_tagged(permit, policy, &keys.payment, req, tag, auto_daily)
                .await?;
        return Ok(PaymentResult {
            id: req.id.clone(),
            status: "approved".into(),
            tx_hash: String::new(),
            detail: String::new(),
            x402: Some(payment),
        });
    }
    let sent = crate::transfer::do_send(
        permit,
        policy,
        &keys.payment,
        &req.token,
        &req.to,
        &req.amount,
        Some(req),
        max_fee_wei,
        tag,
        auto_daily,
    )
    .await;
    result_from_send(&req.id, sent)
}

/// 결제 요청을 거부하고 대기 요청을 제거한다.
/// 진행 중인 승인이나 이미 처리된 결제가 "rejected" 로 덮이지 않도록 `APPROVAL_ARBITER` 잠금 안에서 판정·기록한다.
#[tauri::command]
pub(crate) fn reject_payment(id: String, reason: Option<String>) -> Result<(), String> {
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "거부를 처리할 수 없습니다. 앱을 다시 시작해 주십시오.",
            "Couldn't process the rejection. Please restart the app."
        )
    })?;
    if approval_in_flight() {
        return Err(ts!(
            "결제를 처리하는 중이라 지금은 거부할 수 없습니다. 한참 이대로면 앱을 다시 시작해 주십시오.",
            "That payment is being processed right now, so it can't be rejected — and if it stays this way, restart the app."
        )
        .into());
    }
    let req = super::live_locked(&super::acquire_slot()?).ok_or(ts!(
        "대기 중인 결제 요청이 없습니다",
        "There's no payment request waiting"
    ))?;
    if req.id != id {
        return Err(ts!(
            "요청 ID가 일치하지 않습니다",
            "That request ID doesn't match"
        )
        .into());
    }
    match settled_attempt_result(&req.id) {
        Ok(None) => {}
        Ok(Some(r)) => {
            resolve_request(&req, &r)?;
            return Err(ts!(
                "이 결제는 이미 처리되어 거부할 수 없습니다. 처리 결과를 AI 에게 다시 전했습니다 — 내역을 확인하십시오.",
                "This payment was already processed, so it can't be rejected. Its result was passed to the AI again — check the history."
            )
            .into());
        }
        Err(()) => {
            return Err(ts!(
                "이 결제는 나갔는지 확인하지 못한 상태라 거부할 수 없습니다 — 내역을 확인하십시오.",
                "This payment's outcome couldn't be confirmed, so it can't be rejected — check the history."
            )
            .into());
        }
    }
    let res = PaymentResult {
        id: req.id.clone(),
        status: "rejected".into(),
        tx_hash: String::new(),
        detail: reason
            .unwrap_or_else(|| ts!("사용자가 거부했습니다", "Rejected by the user").into()),
        x402: None,
    };
    // 결과 전달 뒤 요청 회수에 실패해도 재승인되지 않도록 종결 시도 기록을 먼저 남긴다.
    record_terminal_attempt(&req, &res)?;
    resolve_request(&req, &res)
}

/// MCP 서버의 생존 하트비트.
#[derive(Deserialize)]
pub(super) struct McpAlive {
    pub(super) ts: u64,
    #[serde(default)]
    pub(super) client: String,
}

/// 프론트 배지용 AI 연결 상태.
#[derive(Serialize)]
pub(crate) struct AgentStatus {
    connected: bool,
    /// 연결된 클라이언트 이름(모르면 빈 문자열).
    client: String,
}

fn mcp_alive_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("mcp_alive.json"))
}

/// MCP 하트비트(5초 주기)가 15초 이내인지 확인해 AI 연결 상태를 반환한다.
#[tauri::command]
pub(crate) fn get_agent_status() -> AgentStatus {
    let alive = mcp_alive_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<McpAlive>(&s).ok());
    match alive {
        Some(a) if now_secs().saturating_sub(a.ts) <= 15 => AgentStatus {
            connected: true,
            client: a.client,
        },
        _ => AgentStatus {
            connected: false,
            client: String::new(),
        },
    }
}
