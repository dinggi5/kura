// IPC Tauri 커맨드 — 대기 요청 폴링, 비밀번호 승인·거부 처리 및 AI 연결 상태 조회.

use super::approval::{
    approval_in_flight, begin_approval, finish_approval, result_from_send, settled_attempt_result,
    APPROVAL_ARBITER,
};
use super::delivery::{record_terminal_attempt, resolve_request};
use super::watchdog::record_front_poll;
use super::{
    ensure_request_account, ensure_request_chain, live_request, read_request,
    request_account_index, PaymentRequest, PaymentResult,
};
use crate::finance::{FinanceOp, FinancePermit, FINANCE_GATE};
use crate::i18n::{tf, ts};
use crate::store::{jigap_dir, now_secs};
use crate::transfer::{send_eth_approved, send_usdc_approved};
use crate::x402::sign_x402_approved;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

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
    let pending = live_request();
    crate::tray::set_pinned(&app, pending.is_some());
    pending
}

/// 결제 요청을 비밀번호로 승인해 송금·서명을 실행하고 결과를 기록한다.
/// 비밀번호 오류·잠금·한도 초과 등 확실한 실패 시에는 요청 파일을 유지해 재시도·거부를 허용한다.
#[tauri::command]
pub(crate) async fn approve_payment(id: String, password: String) -> Result<PaymentResult, String> {
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::ManualApproval)
        .map_err(|e| e.user_message())?;
    let req = read_request().ok_or(ts!(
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
    ensure_request_chain(&req)?;
    ensure_request_account(&req)?;

    // 검증 시점의 체인과 계정을 작업 전체에 고정해 복호화·RPC 대기 중 설정 전환의 영향을 차단한다.
    let chain = if req.chain_id != 0 {
        req.chain_id
    } else {
        crate::chain::active_chain().chain_id
    };
    let pinned = request_account_index(&req);
    crate::chain::with_pinned_chain(
        chain,
        crate::wallet::with_pinned_account(pinned, approve_pinned(&permit, req, password)),
    )
    .await
}

/// 체인·계정이 고정된 상태에서 승인 처리 구간을 실행한다.
async fn approve_pinned(
    permit: &FinancePermit<'_>,
    req: PaymentRequest,
    password: String,
) -> Result<PaymentResult, String> {
    let _in_flight = begin_approval(permit, &req)?;
    let outcome = approve_kind(permit, &req, password).await;
    finish_approval(permit, &req, outcome)
}

/// 결제 방식(`kind`)별 승인 실행. 알 수 없는 방식은 거절한다.
pub(super) async fn approve_kind(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
    password: String,
) -> Result<PaymentResult, String> {
    use crate::policy::{KIND_TRANSFER, KIND_X402};
    match req.kind.as_str() {
        KIND_X402 => {
            let payment =
                sign_x402_approved(permit, password, req.to.clone(), req.amount.clone()).await?;
            Ok(PaymentResult {
                id: req.id.clone(),
                status: "approved".into(),
                tx_hash: String::new(),
                detail: String::new(),
                x402: Some(payment),
            })
        }
        KIND_TRANSFER => {
            let sent = match req.token.as_str() {
                "USDC" => {
                    send_usdc_approved(permit, password, req.to.clone(), req.amount.clone()).await
                }
                "ETH" => {
                    send_eth_approved(permit, password, req.to.clone(), req.amount.clone()).await
                }
                other => Err(crate::transfer::SendError::Failed(tf!(
                    "지원하지 않는 토큰: {other}",
                    "Unsupported token: {other}"
                ))),
            };
            result_from_send(&req.id, sent)
        }
        other => Err(tf!(
            "이 앱이 모르는 결제 방식이에요({other}). 지갑 앱을 최신 버전으로 업데이트해 주세요.",
            "This app doesn't know that payment kind ({other}). Please update the wallet app."
        )),
    }
}

/// 결제 요청을 거부하고 대기 요청을 제거한다.
/// 진행 중인 승인이나 이미 처리된 결제가 "rejected" 로 덮이지 않도록 `APPROVAL_ARBITER` 잠금 안에서 판정·기록한다.
#[tauri::command]
pub(crate) fn reject_payment(id: String, reason: Option<String>) -> Result<(), String> {
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "거부를 처리할 수 없어요. 앱을 다시 시작해 주세요.",
            "Couldn't process the rejection. Please restart the app."
        )
    })?;
    if approval_in_flight() {
        return Err(ts!(
            "결제를 처리하는 중이라 지금은 거부할 수 없어요. 한참 이대로면 앱을 다시 시작해 주세요.",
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
                "이 결제는 이미 처리돼서 거부할 수 없어요. 처리 결과를 AI 에게 다시 전했어요 — 내역을 확인하세요.",
                "This payment was already processed, so it can't be rejected. Its result was passed to the AI again — check the history."
            )
            .into());
        }
        Err(()) => {
            return Err(ts!(
                "이 결제는 나갔는지 확인하지 못한 상태라 거부할 수 없어요 — 내역을 확인하세요.",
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
    Ok(jigap_dir()?.join("mcp_alive.json"))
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
