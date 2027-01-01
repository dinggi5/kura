// 워커 스케줄 순수 계산. 부동소수점 없이 정수 연산만 쓰고, 시각은 모두 UNIX 초다.
// 다음 예정은 항상 실제 완료 시각에서 다시 세어 절전 복귀 뒤 밀린 실행이 한꺼번에 몰리지 않게 한다.

use std::collections::BTreeMap;

use super::{WorkerRule, WorkerTrigger};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleSchedule {
    pub next_due_at: u64,
    pub every_secs: u64,
}

/// `base_secs`에 ±10% 대칭 지터를 더한다(예: 300초 → 270..=330초).
/// 여러 규칙·여러 기기가 같은 판매자를 같은 순간에 두드리지 않게 퍼뜨린다.
pub fn jittered_interval_secs(base_secs: u64, seed: u64) -> u64 {
    let span = base_secs / 10;
    if span == 0 {
        return base_secs.max(1);
    }
    let offset = seed % (2 * span + 1);
    (base_secs - span + offset).max(1)
}

/// 데몬 시작·규칙 추가 시 첫 예정 시각.
/// 실행 이력이 없거나 주기가 이미 지났으면 지금 1회, 아니면 직전 완료에서 지터 주기 뒤다.
pub fn initial_due_at(now: u64, last_finished_at: Option<u64>, every_secs: u64, seed: u64) -> u64 {
    let Some(last) = last_finished_at else {
        return now;
    };
    if last.saturating_add(every_secs) <= now {
        return now;
    }
    let jittered = jittered_interval_secs(every_secs, seed);
    // 시계가 뒤로 돌아가 직전 완료가 미래로 보여도 한 주기 넘게 미루지 않는다.
    last.saturating_add(jittered)
        .min(now.saturating_add(jittered))
}

/// 실행을 마친 뒤 다음 예정 시각. 밀린 예정 시각이 아니라 완료 시각에서 센다.
pub fn next_due_after_run(finished_at: u64, every_secs: u64, seed: u64) -> u64 {
    finished_at.saturating_add(jittered_interval_secs(every_secs, seed))
}

/// 반복 결제로 막힌 규칙의 다음 예정. 차단 창이 지난 직후로 잡되 원래 주기보다 늦추지 않는다.
pub fn due_after_repeat_block(finished_at: u64, every_secs: u64, seed: u64) -> u64 {
    finished_at
        .saturating_add(crate::REPEAT_WINDOW_SECS + 30 + seed % 60)
        .min(next_due_after_run(finished_at, every_secs, seed))
}

/// 이번 체인에서 켜져 있는 주기 규칙만 남기고, 새 규칙·주기가 바뀐 규칙은 다시 잡는다.
pub fn sync_schedules(
    schedules: &mut BTreeMap<String, RuleSchedule>,
    rules: &[WorkerRule],
    last_runs: &BTreeMap<String, u64>,
    now: u64,
    active_chain_id: u64,
    mut seed_fn: impl FnMut(&str) -> u64,
) {
    let eligible: BTreeMap<&str, u64> = rules
        .iter()
        .filter(|r| r.enabled && r.chain_id == active_chain_id)
        .filter_map(|r| match r.trigger {
            WorkerTrigger::Interval { every_secs } => Some((r.id.as_str(), every_secs)),
            WorkerTrigger::Manual => None,
        })
        .collect();
    schedules.retain(|id, _| eligible.contains_key(id.as_str()));
    for (id, every_secs) in eligible {
        if schedules
            .get(id)
            .is_some_and(|s| s.every_secs == every_secs)
        {
            continue;
        }
        let seed = seed_fn(id);
        schedules.insert(
            id.to_string(),
            RuleSchedule {
                next_due_at: initial_due_at(now, last_runs.get(id).copied(), every_secs, seed),
                every_secs,
            },
        );
    }
}

/// 지금 실행할 규칙 1건(가장 오래 밀린 것, 동률이면 ID 사전순). 한 번에 하나씩만 실행한다.
pub fn next_due_rule(schedules: &BTreeMap<String, RuleSchedule>, now: u64) -> Option<String> {
    schedules
        .iter()
        .filter(|(_, s)| s.next_due_at <= now)
        .min_by(|a, b| a.1.next_due_at.cmp(&b.1.next_due_at).then(a.0.cmp(b.0)))
        .map(|(id, _)| id.clone())
}

/// 다음 깨어날 때까지의 초. 규칙 파일 변경을 늦지 않게 보도록 `max_poll_secs`로 묶는다.
pub fn next_wakeup_secs(
    schedules: &BTreeMap<String, RuleSchedule>,
    now: u64,
    max_poll_secs: u64,
) -> u64 {
    schedules
        .values()
        .map(|s| s.next_due_at.saturating_sub(now))
        .min()
        .unwrap_or(max_poll_secs)
        .min(max_poll_secs)
        .max(1)
}
