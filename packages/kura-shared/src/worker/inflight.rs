// 서명을 보낸 실행의 추적 — 도중에 끊긴 실행을 «결과 불명»으로 되살리고, 불명이 이어지는 규칙을 멈춘다.
// 모두 실행 기록 파일 안에 함께 두어 같은 잠금과 원자적 교체를 쓴다.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use super::storage::{apply_run, update_runs};
use super::{
    NotifyPolicy, WorkerRule, WorkerRunRecord, WorkerRunStatus, WorkerRunTrigger, WorkerRunsFile,
    WorkerTrigger,
};

/// 돈이 나갔는지 모르거나 낸 값을 못 받은 실행이 이만큼 이어지면 예약 실행을 멈춘다.
pub const UNSETTLED_STOP_COUNT: u32 = 2;
/// 데몬이 사는 동안 쥐는 잠금 파일. 잡히면 예약 실행 중인 프로세스가 없다는 뜻이다.
pub const WORKER_DAEMON_LOCK_FILE: &str = "worker_daemon.lock";
const MAX_IN_FLIGHT: usize = 16;
pub(super) const MAX_UNSETTLED_KEYS: usize = 64;

/// 서명을 보냈지만 아직 결과를 남기지 못한 실행.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerRunStart {
    pub run_id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub chain_id: u64,
    pub trigger: WorkerRunTrigger,
    pub notify: NotifyPolicy,
    pub started_at: u64,
    pub amount_usdc: String,
}

/// 규칙별 연속 불명 횟수와 마지막 시각.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UnsettledStreak {
    pub count: u32,
    pub at: u64,
}

/// 돈이 나갔을 수 있는데 제값을 받지 못한 실행인지.
pub fn is_unsettled_run(r: &WorkerRunRecord) -> bool {
    r.status == WorkerRunStatus::Uncertain
        || (r.status != WorkerRunStatus::Ok && r.paid_usdc.is_some())
}

/// 결제 없이 끝난 실행은 이어진 횟수를 바꾸지 않는다. 성공만 횟수를 지운다.
pub(super) fn track_unsettled(map: &mut BTreeMap<String, UnsettledStreak>, r: &WorkerRunRecord) {
    if r.status == WorkerRunStatus::Ok {
        map.remove(&r.rule_id);
    } else if is_unsettled_run(r) {
        let s = map
            .entry(r.rule_id.clone())
            .or_insert(UnsettledStreak { count: 0, at: 0 });
        s.count = s.count.saturating_add(1);
        s.at = s.at.max(r.finished_at);
    }
    while map.len() > MAX_UNSETTLED_KEYS {
        let Some(oldest) = map.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone()) else {
            break;
        };
        map.remove(&oldest);
    }
}

impl WorkerRunsFile {
    /// 불명이 이어져 예약 실행을 멈춘 규칙인지. 그 뒤에 규칙을 다시 저장했으면 풀린 것으로 본다.
    pub fn is_halted(&self, rule: &WorkerRule) -> bool {
        self.unsettled
            .get(&rule.id)
            .is_some_and(|s| s.count >= UNSETTLED_STOP_COUNT && s.at > rule.updated_at)
    }

    /// 이 실행이 불명으로 끝나면 규칙이 멈추는지(저장소 기록용 — 규칙 메타 없음).
    pub fn halts_after(&self, rule_id: &str) -> bool {
        self.unsettled.get(rule_id).map_or(0, |s| s.count) + 1 >= UNSETTLED_STOP_COUNT
    }

    /// 주기 규칙이 이번 불명 실행으로 멈추는지(`updated_at` 이전 이력과 수동 규칙은 제외).
    pub fn halts_after_rule(&self, rule: &WorkerRule) -> bool {
        if !matches!(rule.trigger, WorkerTrigger::Interval { .. }) {
            return false;
        }
        let prior = self
            .unsettled
            .get(&rule.id)
            .filter(|s| s.at > rule.updated_at)
            .map_or(0, |s| s.count);
        prior + 1 >= UNSETTLED_STOP_COUNT
    }
}

/// 규칙을 다시 저장·삭제·초기화한 뒤 누적 불명 횟수를 비워 재개 후 1회만으로 재중단되지 않게 한다.
pub fn clear_worker_unsettled_in(dir: &Path, rule_id: Option<&str>) -> Result<(), String> {
    let current = super::read_worker_runs_in(dir)?;
    let has = match rule_id {
        Some(id) => current.unsettled.contains_key(id),
        None => !current.unsettled.is_empty(),
    };
    if !has {
        return Ok(());
    }
    update_runs(dir, |file| match rule_id {
        Some(id) => {
            file.unsettled.remove(id);
        }
        None => file.unsettled.clear(),
    })
    .map(|_| ())
}

/// 서명을 보내기 직전에 남긴다. 남기지 못하면 결제를 보내지 않아야 한다.
pub fn mark_worker_run_sent_in(dir: &Path, start: WorkerRunStart) -> Result<(), String> {
    update_runs(dir, |file| {
        file.in_flight.retain(|s| s.run_id != start.run_id);
        file.in_flight.push(start);
        let extra = file.in_flight.len().saturating_sub(MAX_IN_FLIGHT);
        file.in_flight.drain(..extra);
    })
    .map(|_| ())
}

/// 이미 끝난 프로세스가 남긴 실행을 «결과 불명»으로 옮긴다. 살아 있는 실행은 `dead`가 걸러야 한다.
/// 완료 시각은 확실히 아는 마지막 시각인 시작 시각으로 적는다.
pub fn recover_interrupted_runs_in(
    dir: &Path,
    summary: &str,
    dead: impl Fn(&WorkerRunStart) -> bool,
) -> Result<Vec<WorkerRunRecord>, String> {
    // 대부분은 남은 실행이 없으므로 쓰기 없이 끝낸다.
    if !super::read_worker_runs_in(dir)?.in_flight.iter().any(&dead) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    update_runs(dir, |file| {
        let (lost, alive): (Vec<_>, Vec<_>) =
            std::mem::take(&mut file.in_flight).into_iter().partition(&dead);
        file.in_flight = alive;
        for s in lost {
            let record = WorkerRunRecord {
                run_id: s.run_id,
                rule_id: s.rule_id,
                rule_name: s.rule_name,
                chain_id: s.chain_id,
                trigger: s.trigger,
                started_at: s.started_at,
                finished_at: s.started_at,
                status: WorkerRunStatus::Uncertain,
                http_status: None,
                paid_usdc: None,
                quoted_usdc: Some(s.amount_usdc),
                settlement_tx: None,
                body_sha256: None,
                changed: false,
                should_notify: false,
                summary: summary.to_string(),
                detail: String::new(),
            };
            out.push(apply_run(file, Some(s.notify), record));
        }
    })?;
    Ok(out)
}
