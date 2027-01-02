// 워커 화면용 보기 — 규칙·감독 상태·키·위임장·세션을 그때그때 다시 읽어 한 번에 돌려준다.

use super::bridge::once_active;
use super::storage::{self, RulesIntegrity};
use super::supervisor::Core;
use crate::agents::view::{self, MandateView};
use crate::agents::{keys, MandateStore};
use crate::chain::active_chain;
use crate::i18n::{tf, ts};
use crate::ipc::agent_view::AgentUsage;
use crate::policy::worker::{WorkerRule, WorkerRunRecord, WorkerRunStatus, WorkerTrigger};
use crate::policy::WORKER_AGENT_ID;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Clone, Debug)]
pub(crate) struct WorkerRulesView {
    pub(crate) paused: bool,
    pub(crate) rules: Vec<WorkerRule>,
    pub(crate) integrity_ok: bool,
    pub(crate) integrity_error: Option<String>,
    pub(crate) chain_id: u64,
}

#[derive(Serialize, Clone, Debug)]
pub(crate) struct WorkerRunsView {
    pub(crate) runs: Vec<WorkerRunRecord>,
}

#[derive(Serialize, Clone, Debug)]
pub(crate) struct WorkerStatusView {
    pub(crate) state: String,
    pub(crate) pid: Option<u32>,
    pub(crate) started_at: Option<u64>,
    pub(crate) consecutive_failures: u32,
    pub(crate) max_retries: u32,
    pub(crate) retry_at: Option<u64>,
    pub(crate) last_error: Option<String>,
    pub(crate) paused: bool,
    pub(crate) integrity_ok: bool,
    pub(crate) integrity_error: Option<String>,
    pub(crate) chain_id: u64,
    pub(crate) total_rules: usize,
    pub(crate) active_rules: usize,
    pub(crate) next_due_at: Option<u64>,
    /// 결과 불명이 이어져 예약 실행을 멈춘 규칙 ID.
    pub(crate) halted_rules: Vec<String>,
    pub(crate) key_registered: bool,
    pub(crate) key_file: bool,
    pub(crate) key_address: Option<String>,
    pub(crate) alive: bool,
    pub(crate) keyed: bool,
    pub(crate) mandate: Option<MandateView>,
    pub(crate) mandate_error: Option<String>,
    pub(crate) mandate_usage: Option<AgentUsage>,
    pub(crate) autopay_ready: bool,
    pub(crate) run_once_active: bool,
}

/// 규칙 목록. 무결성이 깨졌으면 규칙을 보여 주지 않고 사유만 돌려준다.
pub(super) fn rules_view() -> WorkerRulesView {
    let chain_id = active_chain().chain_id;
    let (paused, rules, integrity_error) = match storage::load_verified_rules() {
        RulesIntegrity::Fresh => (false, Vec::new(), None),
        RulesIntegrity::Verified(f) => (f.paused, f.rules, None),
        RulesIntegrity::Tampered => (false, Vec::new(), Some(storage::tampered())),
        RulesIntegrity::StoreUnavailable(e) => (false, Vec::new(), Some(e)),
    };
    WorkerRulesView {
        paused,
        rules,
        integrity_ok: integrity_error.is_none(),
        integrity_error,
        chain_id,
    }
}

/// 상태 화면용 보기. 규칙·키·위임장·세션을 그때그때 다시 읽는다.
pub(super) fn status_view(core: Core) -> WorkerStatusView {
    let chain_id = active_chain().chain_id;
    let now = crate::store::now_secs();
    let (paused, integrity_ok, integrity_error, rules) = match storage::load_verified_rules() {
        RulesIntegrity::Fresh => (false, true, None, Vec::new()),
        RulesIntegrity::Verified(f) => (f.paused, true, None, f.rules),
        RulesIntegrity::Tampered => (false, false, Some(storage::tampered()), Vec::new()),
        RulesIntegrity::StoreUnavailable(e) => (false, false, Some(e), Vec::new()),
    };
    let runs = storage::runs_file();
    let halted_rules: Vec<String> = rules
        .iter()
        .filter(|r| {
            r.enabled
                && r.chain_id == chain_id
                && matches!(r.trigger, WorkerTrigger::Interval { .. })
                && runs.is_halted(r)
        })
        .map(|r| r.id.clone())
        .collect();
    let active: Vec<(&str, u64)> = rules
        .iter()
        .filter(|r| r.enabled && r.chain_id == chain_id && !halted_rules.contains(&r.id))
        .filter_map(|r| match r.trigger {
            WorkerTrigger::Interval { every_secs } => Some((r.id.as_str(), every_secs)),
            WorkerTrigger::Manual => None,
        })
        .collect();
    // 데몬의 지터(±10%)를 뺀 추정치다.
    let next_due_at = (!paused && !active.is_empty())
        .then(|| runs.last_finished_by_rule())
        .and_then(|last| {
            active
                .iter()
                .map(|(id, every)| {
                    last.get(*id)
                        .map_or(now, |l| l.saturating_add(*every).max(now))
                })
                .min()
        });
    let sealed = crate::seal::gate::sealed_agents().ok();
    let entry = sealed.as_ref().and_then(|s| s.agents.get(WORKER_AGENT_ID));
    let (mandate, mandate_error) = match (sealed.as_ref(), entry) {
        (Some(s), Some(e)) => {
            match MandateStore::load(s.chain_id).active_for(
                e,
                WORKER_AGENT_ID,
                s.chain_id,
                &s.owner,
            ) {
                Ok(m) => (m.as_ref().map(MandateView::from), None),
                Err(err) => (None, Some(err)),
            }
        }
        _ => (None, None),
    };
    let mandate_usage = mandate
        .as_ref()
        .and_then(|_| crate::ipc::agent_view::agent_usages().ok())
        .and_then(|all| all.into_iter().find(|u| u.agent == WORKER_AGENT_ID));
    let key_file = keys::read_key(WORKER_AGENT_ID).is_ok_and(|k| k.is_some());
    let (alive, keyed) = view::alive_info(WORKER_AGENT_ID);
    WorkerStatusView {
        state: core.state.as_str().into(),
        pid: core.pid,
        started_at: core.started_at,
        consecutive_failures: core.failures,
        max_retries: super::machine::MAX_CRASH_RETRIES,
        retry_at: core.retry_at,
        last_error: core.last_error,
        paused,
        integrity_ok,
        integrity_error,
        chain_id,
        total_rules: rules.len(),
        active_rules: active.len(),
        next_due_at,
        halted_rules,
        key_registered: entry.is_some(),
        key_file,
        key_address: entry.map(|e| e.address.clone()),
        alive,
        keyed,
        mandate,
        mandate_error,
        mandate_usage,
        autopay_ready: crate::session::is_autopay_ready(chain_id),
        run_once_active: once_active(),
    }
}

/// 데몬이 남긴 실행 기록을 화면에 보내고, 규칙이 알림을 원하면 OS 알림을 띄운다.
pub(super) fn publish_record(app: &AppHandle, record: &WorkerRunRecord) {
    let _ = app.emit("worker://run", record);
    if record.should_notify {
        let hide = crate::seal::gate::checked_settings().map_or(true, |s| s.notify_hide_amount);
        let (title, body) = run_notice(record, hide);
        crate::notify::show_notification(&title, &body);
    }
}

fn status_label(s: WorkerRunStatus) -> &'static str {
    match s {
        WorkerRunStatus::Ok => ts!("완료", "Done"),
        WorkerRunStatus::SkippedPrice => ts!("가격 초과로 건너뜀", "Skipped: over price"),
        WorkerRunStatus::PausedLocked => ts!("보류", "On hold"),
        WorkerRunStatus::Blocked => ts!("차단", "Blocked"),
        WorkerRunStatus::Uncertain => ts!("결과 불명", "Result unknown"),
        WorkerRunStatus::Error => ts!("오류", "Error"),
    }
}

/// 알림 `(제목, 본문)`. 금액 숨김이면 규칙명과 상태만 보인다(요약에도 금액이 들어 있을 수 있다).
pub(super) fn run_notice(r: &WorkerRunRecord, hide_amount: bool) -> (String, String) {
    let title = tf!("자동화 · {}", "Automation · {}", r.rule_name);
    let label = status_label(r.status);
    if hide_amount {
        return (title, label.to_string());
    }
    let mut body = label.to_string();
    if let Some(paid) = &r.paid_usdc {
        body.push_str(&format!(" · {paid} USDC"));
    }
    if !r.summary.is_empty() {
        body.push_str(" · ");
        body.push_str(&r.summary);
    }
    (title, body)
}
