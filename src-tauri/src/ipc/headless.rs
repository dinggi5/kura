// 무인 요청(`headless_auto_only`) 처리 — 승인 창을 띄우지 않고 자율 경로로만 끝낸다.
// 사람 승인으로 넘길 조건이면 결제하지 않고 보류·차단 결과를 돌려줘 워커가 다음 실행을 정하게 한다.

use super::approval::{approval_in_flight, settled_attempt_result, APPROVAL_ARBITER};
use super::delivery::{record_terminal_attempt, release_slot};
use super::{acquire_slot, agent_gate, live_locked, live_request, PaymentRequest, PaymentResult};
use crate::policy::worker::{
    HEADLESS_BLOCKED_PREFIX, HEADLESS_PAUSED_LOCKED_PREFIX, HEADLESS_REPEAT_PREFIX,
};
use crate::session::HeadlessOutcome;
use std::sync::atomic::{AtomicBool, Ordering};

/// 무인 처리는 한 번에 한 건만 돈다. 감시 스레드와 프론트 폴링이 같은 요청을 겹쳐 띄우지 않게 한다.
static HEADLESS_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct InFlight;

impl InFlight {
    fn claim() -> Option<Self> {
        HEADLESS_IN_FLIGHT
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
            .then_some(Self)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        HEADLESS_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

/// 대기 요청이 무인 요청이면 처리 태스크를 띄운다. 이미 처리 중이면 다음 틱에 다시 본다.
pub(crate) fn spawn_if_pending() {
    let Some(req) = live_request().filter(|r| r.headless_auto_only) else {
        return;
    };
    let Some(flight) = InFlight::claim() else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        let _flight = flight;
        handle_headless_request(req).await;
    });
}

pub(crate) async fn handle_headless_request(req: PaymentRequest) {
    if !req.headless_auto_only {
        return;
    }
    match crate::session::try_headless_auto(req.clone()).await {
        HeadlessOutcome::Approved(_) | HeadlessOutcome::RetryLater => {}
        HeadlessOutcome::PausedLocked(reason) => {
            finish_headless_rejection(&req, HEADLESS_PAUSED_LOCKED_PREFIX, &reason, false);
        }
        HeadlessOutcome::Repeat(reason) => {
            finish_headless_rejection(&req, HEADLESS_REPEAT_PREFIX, &reason, true);
        }
        HeadlessOutcome::Blocked {
            reason,
            log_blocked,
        } => {
            finish_headless_rejection(&req, HEADLESS_BLOCKED_PREFIX, &reason, log_blocked);
        }
    }
}

/// 보류·차단 결과를 실패로 전달하고 요청을 회수한다.
/// 승인 진행 중이거나 이미 결말이 있는 요청은 건드리지 않는다(`reject_payment`와 같은 잠금·판정).
fn finish_headless_rejection(
    req: &PaymentRequest,
    prefix: &str,
    reason: &str,
    log_blocked: bool,
) {
    // 판정은 내역·봉인 파일을 읽으므로 잠금 전에 한다. 서명 불일치는 위조 가능해 에이전트에 귀속하지 않는다.
    let tag = log_blocked.then(|| match agent_gate::context(req) {
        Ok(ctx) => ctx.tag(req).map(|t| t.without_mandate()),
        Err(agent_gate::GateError::Refuse {
            verdict: crate::agents::Verdict::Registered { id, .. },
            ..
        }) => Some(crate::history::AgentTag {
            agent: id,
            project: if crate::policy::project_ok(&req.project) {
                req.project.clone()
            } else {
                String::new()
            },
            mandate: String::new(),
        }),
        Err(_) => None,
    });
    let Ok(_lock) = APPROVAL_ARBITER.lock() else {
        return;
    };
    if approval_in_flight() {
        return;
    }
    let Ok(slot) = acquire_slot() else { return };
    if !live_locked(&slot).is_some_and(|live| super::review::same_pending(req, &live)) {
        return;
    }
    if !matches!(settled_attempt_result(&req.id), Ok(None)) {
        return;
    }
    let detail = format!("{prefix}: {reason}");
    let res = PaymentResult {
        id: req.id.clone(),
        status: "failed".into(),
        tx_hash: String::new(),
        detail: detail.clone(),
        x402: None,
    };
    // 결과를 넘긴 뒤 회수에 실패해도 다시 처리되지 않도록 종결 기록을 먼저 남긴다.
    if record_terminal_attempt(req, &res).is_err() {
        return;
    }
    if let Some(tag) = tag {
        crate::x402::log_request_blocked(req, &detail, tag.as_ref());
    }
    if let Err(e) = release_slot(&slot, req, &res) {
        eprintln!("[ipc] 무인 처리 결과 전달 실패: {e}");
    }
}

/// 승인 창·창 깨우기에 올릴 요청. 무인 요청은 사람에게 보이지 않는다.
pub(super) fn visible(live: Option<PaymentRequest>) -> Option<PaymentRequest> {
    live.filter(|r| !r.headless_auto_only)
}

/// 무인 요청이면 처리 태스크를 띄우고 화면에서는 가린다.
pub(super) fn screen(live: Option<PaymentRequest>) -> Option<PaymentRequest> {
    if live.as_ref().is_some_and(|r| r.headless_auto_only) {
        spawn_if_pending();
    }
    visible(live)
}
