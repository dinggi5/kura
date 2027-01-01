// 무인 처리(`headless_auto_only`) — 격리 워커 요청을 사람 승인 창 없이 자율 경로로만 끝낸다.
// 자율 승인과 같은 경로 판정·실행(`autopay::route`·`commit`)을 쓰고, 사람에게 넘길 조건은 결제하지 않고 차단한다.

use super::autopay::{commit, route, Commit};
use super::{auto_lock_secs, session_signer, NEEDS_PASSWORD};
use crate::{
    agents::Verdict,
    chain::with_pinned_chain,
    finance::{FinanceOp, FinancePermit, GateError, FINANCE_GATE},
    history::corpus::GuardScope,
    i18n::ts,
    ipc::{self, agent_gate, risk, PaymentRequest, PaymentResult},
    policy::{KIND_X402, WORKER_AGENT_ID},
    seal::gate::{checked_settings, VerifiedPolicy, BLOCKED},
    store::now_secs,
    wallet::{identity::current_root_owner, with_pinned_account},
};

/// 무인 처리 결말. 사람 승인 창으로 넘기는 경로가 없어 보류·차단·재시도로만 나눈다.
pub(crate) enum HeadlessOutcome {
    Approved(Box<PaymentResult>),
    PausedLocked(String),
    /// 같은 결제가 최근에 나가 막았다. 차단 창이 지나면 풀리므로 워커가 곧 다시 시도한다.
    Repeat(String),
    /// `log_blocked`가 참이면 종결 시 차단 내역을 1회 남긴다(이미 하위 단계가 남겼으면 거짓).
    Blocked { reason: String, log_blocked: bool },
    RetryLater,
}

fn blocked_out(reason: String) -> HeadlessOutcome {
    HeadlessOutcome::Blocked {
        reason,
        log_blocked: true,
    }
}

/// 격리 워커가 서명한 무인 요청을 자율 경로로만 처리한다. 사람 승인으로 넘길 조건이면 결제하지 않고 차단한다.
pub(crate) async fn try_headless_auto(req: PaymentRequest) -> HeadlessOutcome {
    let permit = match FINANCE_GATE.try_enter(FinanceOp::AutoApproval) {
        Ok(permit) => permit,
        Err(GateError::Busy(_)) => return HeadlessOutcome::RetryLater,
        Err(e) => return blocked_out(e.user_message()),
    };
    let settings = match checked_settings() {
        Ok(s) => s,
        Err(e) => return blocked_out(e),
    };
    if ipc::pending_for_approval(&req.id).is_err() {
        // 아직 남아 있는데 네트워크·계정이 어긋난 요청만 차단하고, 사라졌거나 바뀐 요청은 건드리지 않는다.
        let present = ipc::live_request().is_some_and(|live| live.id == req.id);
        return match ipc::ensure_request_chain(&req)
            .and_then(|()| ipc::ensure_request_account(&req))
        {
            Err(e) if present => blocked_out(e),
            _ => HeadlessOutcome::RetryLater,
        };
    }
    let account = ipc::request_account_index(&req);
    let idle = auto_lock_secs(&settings);
    with_pinned_chain(
        settings.chain_id,
        with_pinned_account(account, headless_work(permit, req, idle)),
    )
    .await
}

async fn headless_work(
    permit: FinancePermit<'_>,
    req: PaymentRequest,
    idle: u64,
) -> HeadlessOutcome {
    use HeadlessOutcome::{Blocked, PausedLocked, RetryLater};
    if ipc::ensure_current(&req).is_err() {
        return RetryLater;
    }
    if req.kind != KIND_X402 || req.token != "USDC" {
        return blocked_out(kind_message());
    }
    let agent = match agent_gate::context(&req) {
        Ok(agent) => agent,
        Err(e) => return blocked_out(e.message()),
    };
    // 무인 결제는 등록된 격리 워커 키만 쓸 수 있다. 다른 에이전트·키 없는 연결은 플래그만 붙여 와도 막는다.
    if !matches!(&agent.verdict, Verdict::Registered { id, .. } if id == WORKER_AGENT_ID) {
        return blocked_out(not_worker());
    }
    let Ok(owner) = current_root_owner() else {
        return blocked_out(BLOCKED.into());
    };
    let Some(keys) = session_signer(&owner, idle) else {
        return PausedLocked(locked());
    };
    let policy = match VerifiedPolicy::for_payment(&keys) {
        Ok(p) => p,
        Err(e) => return blocked_out(e),
    };
    // 규칙 파일이 변조·일시정지면 워커 쪽 판정과 무관하게 앱이 다시 막는다.
    if let Err(reason) = crate::worker::verify_rules_for_headless() {
        return blocked_out(reason);
    }
    match crate::limits::is_autopay_recovered(policy.chain_id) {
        Ok(false) => {}
        Ok(true) => return PausedLocked(recovered()),
        Err(e) => return blocked_out(e),
    }
    let Ok(scope) = GuardScope::active() else {
        return blocked_out(BLOCKED.into());
    };
    let report =
        risk::assess_with_policy_epoch(&req, &scope, now_secs(), FINANCE_GATE.policy_epoch());
    let route = match route(&req, &agent, &report, &policy, idle) {
        Ok(route) => route,
        Err(e) if e == NEEDS_PASSWORD
            && report.risks.iter().any(|r| matches!(r, risk::Risk::Repeat { .. })) =>
        {
            return HeadlessOutcome::Repeat(repeated());
        }
        Err(e) => return blocked_out(blocked(e)),
    };
    match commit(permit, &req, &keys, &policy, &agent, route).await {
        Ok(result) => HeadlessOutcome::Approved(Box::new(result)),
        Err(Commit::Begin(e)) if ipc::begin_is_transient(&e) => RetryLater,
        Err(Commit::Begin(e)) => blocked_out(e),
        Err(Commit::Failed { reason, logged }) => {
            if reason == GateError::SessionInvalidated.user_message()
                || crate::limits::is_recovered_message(&reason)
            {
                return PausedLocked(reason);
            }
            Blocked {
                reason: blocked(reason),
                log_blocked: !logged,
            }
        }
    }
}

// 보류·차단 사유 문구. 워커 실행 기록에 그대로 남는다.
fn kind_message() -> String {
    ts!(
        "무인 결제는 x402 USDC 결제만 처리합니다 — 아무것도 결제하지 않았습니다.",
        "Unattended payments only cover x402 USDC — nothing was paid."
    )
    .into()
}

fn not_worker() -> String {
    ts!(
        "격리 워커로 등록된 키가 서명한 요청만 무인으로 결제합니다 — 아무것도 결제하지 않았습니다.",
        "Only requests signed by the registered isolated worker key are paid unattended — nothing was paid."
    )
    .into()
}

fn locked() -> String {
    ts!(
        "자율 결제 세션이 잠겨 있어 결제를 미뤘습니다 — 앱에서 세션을 열면 다음 실행부터 진행합니다.",
        "The autopay session is locked, so the payment was put off — unlock it in the app and the next run goes ahead."
    )
    .into()
}

fn recovered() -> String {
    ts!(
        "지출 기록을 복구한 날이라 오늘은 자율 결제를 쉽니다 — 내일 다시 진행합니다.",
        "Spending records were restored today, so autopay is paused until tomorrow."
    )
    .into()
}

fn repeated() -> String {
    ts!(
        "같은 결제를 10분 안에 이미 해서 결제하지 않았습니다 — 10분이 지나면 다시 시도합니다.",
        "The same payment already went out within 10 minutes, so it wasn't paid — it will be tried again after that."
    )
    .into()
}

/// 사람 승인 전환 신호는 무인 경로에서 쓸 수 없으므로 조건 미충족 사유로 바꾼다.
fn blocked(e: String) -> String {
    if e != NEEDS_PASSWORD {
        return e;
    }
    ts!(
        "자율 결제 조건(한도·허용 판매자·AI 예산·위험 신호)에 맞지 않아 무인으로 결제하지 않았습니다.",
        "This payment doesn't meet the autopay conditions (limits, allowed sellers, AI budget, risk checks), so it wasn't paid unattended."
    )
    .into()
}

/// 결과 상태만 드러낸다. 서명 페이로드는 로그·단언 메시지에 남기지 않는다.
impl std::fmt::Debug for HeadlessOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Approved(r) => f.debug_tuple("Approved").field(&r.status).finish(),
            Self::PausedLocked(s) => f.debug_tuple("PausedLocked").field(s).finish(),
            Self::Repeat(s) => f.debug_tuple("Repeat").field(s).finish(),
            Self::Blocked { reason, .. } => f.debug_tuple("Blocked").field(reason).finish(),
            Self::RetryLater => f.write_str("RetryLater"),
        }
    }
}
