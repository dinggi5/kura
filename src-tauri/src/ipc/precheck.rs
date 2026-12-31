// 승인 창 전 거절 — 서명 불일치·위임장 밖·판매자 빈도 초과 요청은 창을 띄우지 않고 실패로 끝낸다.
// 요청마다 한 번만 본다. 창이 뜬 뒤 바뀐 사용액은 승인 직전 재검사와 예약이 맡는다.

use super::agent_gate::{self, GateError};
use super::approval::{approval_in_flight, settled_attempt_result, APPROVAL_ARBITER};
use super::delivery::{record_terminal_attempt, release_slot};
use super::{acquire_slot, live_locked, PaymentRequest, PaymentResult};
use crate::agent_spend::{self, Clock};
use crate::agents::Verdict;
use crate::history::AgentTag;
use std::sync::Mutex;

static PRECHECKED: Mutex<String> = Mutex::new(String::new());

/// 창 없이 돌려보낼 사유와 내역 표지. 판정 자체를 못 하면 None(승인 단계가 닫힌 쪽으로 막는다).
pub(crate) fn refusal_for_tagged(req: &PaymentRequest) -> Option<(String, Option<AgentTag>)> {
    let ctx = match agent_gate::context(req) {
        Ok(ctx) => ctx,
        Err(GateError::Refuse { reason, verdict }) => {
            // 서명 불일치(BadSig)는 위조 가능하므로 에이전트에 귀속하지 않고,
            // 검증된 등록 에이전트의 판매자 빈도 초과만 위임장 표지 없이 에이전트에 귀속한다.
            let tag = match verdict {
                Verdict::Registered { id, .. } => Some(AgentTag {
                    agent: id,
                    project: if crate::policy::project_ok(&req.project) {
                        req.project.clone()
                    } else {
                        String::new()
                    },
                    mandate: String::new(),
                }),
                _ => None,
            };
            return Some((reason, tag));
        }
        Err(GateError::Fail(_)) => return None,
    };
    if matches!(&ctx.verdict, Verdict::Registered { id, .. } if id == crate::policy::WORKER_AGENT_ID)
    {
        if let crate::worker::WorkerRulesGate::Blocked(reason) = crate::worker::check_rules_gate() {
            return Some((reason, ctx.tag(req).map(|t| t.without_mandate())));
        }
    }
    ctx.mandate.as_ref()?;
    let snap = agent_spend::snapshot(&ctx.owner, ctx.chain_id).ok()?;
    let clock = Clock::now();
    let out = ctx.outside(&snap, clock.now, clock.today).ok()??;
    Some((
        agent_gate::outside_message(&out, crate::chain::active_chain().usdc_decimals),
        ctx.tag(req),
    ))
}

fn already_checked(id: &str) -> bool {
    PRECHECKED.lock().is_ok_and(|done| *done == id)
}

fn mark_checked(id: &str) {
    if let Ok(mut done) = PRECHECKED.lock() {
        id.clone_into(&mut done);
    }
}

/// 대기 요청을 한 번 판정하고, 밖이면 실패 결과를 적어 요청을 회수한다.
/// 승인 진행 중이거나 이미 결말이 있는 요청은 건드리지 않는다(`reject_payment`와 같은 잠금·판정).
pub(crate) fn refuse_outside() {
    let Some(req) = super::live_request() else {
        return;
    };
    // 무인 요청은 `HEADLESS_*` 접두사·잠금 보류 우선순위를 지키도록 전용 핸들러가 전담한다.
    if req.headless_auto_only {
        return;
    }
    if already_checked(&req.id) {
        return;
    }
    // 장부·내역이 활성 체인·계정 기준이라 다른 계정·체인 요청은 판정하지 않는다(승인 단계가 거부한다).
    if super::ensure_request_chain(&req).is_err() || super::ensure_request_account(&req).is_err() {
        return;
    }
    let refusal = refusal_for_tagged(&req);
    let Ok(_lock) = APPROVAL_ARBITER.lock() else {
        return;
    };
    if approval_in_flight() {
        return;
    }
    let Ok(slot) = acquire_slot() else { return };
    if !live_locked(&slot).is_some_and(|live| super::review::same_pending(&req, &live)) {
        return;
    }
    mark_checked(&req.id);
    let Some((detail, tag)) = refusal else { return };
    if !matches!(settled_attempt_result(&req.id), Ok(None)) {
        return;
    }
    let res = PaymentResult {
        id: req.id.clone(),
        status: "failed".into(),
        tx_hash: String::new(),
        detail: detail.clone(),
        x402: None,
    };
    // 결과를 넘긴 뒤 회수에 실패해도 다시 승인되지 않도록 종결 기록을 먼저 남긴다.
    if record_terminal_attempt(&req, &res).is_err() {
        return;
    }
    crate::x402::log_request_blocked(&req, &detail, tag.as_ref());
    if let Err(e) = release_slot(&slot, &req, &res) {
        eprintln!("[ipc] 거절 결과 전달 실패: {e}");
    }
}
