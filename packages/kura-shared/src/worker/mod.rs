// 격리 자동화 워커(`kura worker`)의 규칙·실행 기록 스키마와 순수 판정 규칙.
// 규칙 파일은 GUI가 쓰고 워커 데몬은 읽기만 하며, 실행 기록은 워커가 잠금 안에서 덧붙인다.
// 모든 판정은 실패 시 실행하지 않는 쪽(fail-closed)으로 기운다.

use serde::{Deserialize, Serialize};

mod inflight;
mod schedule;
mod storage;
mod validate;

pub use inflight::{
    clear_worker_unsettled_in, is_unsettled_run, mark_worker_run_sent_in,
    recover_interrupted_runs_in, UnsettledStreak, WorkerRunStart, UNSETTLED_STOP_COUNT,
    WORKER_DAEMON_LOCK_FILE,
};
pub use schedule::{
    due_after_repeat_block, initial_due_at, jittered_interval_secs, next_due_after_run,
    next_due_rule, next_wakeup_secs, sync_schedules, RuleSchedule,
};
pub use storage::{
    append_worker_run_in, append_worker_run_with_notify_in, open_lock_nofollow,
    read_worker_rules_in, read_worker_runs_in, read_worker_unlock_in, signal_worker_unlock_in,
    worker_rules_path, worker_runs_path, write_worker_rules_in, WORKER_RUNS_LOCK_FILE,
};
pub use validate::{
    parse_usdc_micro_units, rule_id_ok, sanitize_run_text, service_id_ok, validate_worker_rule,
    validate_worker_rules_file,
};

pub const WORKER_RULES_FILE: &str = "worker_rules.json";
pub const WORKER_RUNS_FILE: &str = "worker_runs.json";
pub const WORKER_RULES_VERSION: u32 = 1;
pub const WORKER_RUNS_VERSION: u32 = 1;
pub const MAX_WORKER_RULES: usize = 20;
pub const WORKER_RULES_MAX_BYTES: usize = 256 * 1024;
pub const WORKER_RUNS_MAX_ENTRIES: usize = 100;
pub const WORKER_RUNS_MAX_BYTES: usize = 512 * 1024;
/// 판매자 부담과 의도치 않은 지출 속도를 함께 묶는 최소 주기(12분).
/// 지터로 10% 당겨져도 반복 결제 차단 창(`REPEAT_WINDOW_SECS`)보다 길어야 정상 실행이 막히지 않는다.
pub const MIN_INTERVAL_SECS: u64 = 720;
/// 예전에 허용한 최소 주기. 이미 저장된 규칙은 거부하지 않고 `MIN_INTERVAL_SECS`로 올려 읽는다.
const LEGACY_MIN_INTERVAL_SECS: u64 = 300;
pub const MAX_INTERVAL_SECS: u64 = 30 * 24 * 3600;
pub const MAX_STATIC_BODY_BYTES: usize = 16 * 1024;
pub const MAX_RULE_NAME_CHARS: usize = 64;
pub const MAX_RULE_MEMO_CHARS: usize = 120;
pub const MAX_SUMMARY_CHARS: usize = 400;
pub const MAX_ERROR_CHARS: usize = 300;
/// 앱 미실행·세션 잠김처럼 사용자가 풀면 다시 진행할 수 있는 보류 사유 접두사.
pub const HEADLESS_PAUSED_LOCKED_PREFIX: &str = "HEADLESS_PAUSED_LOCKED";
/// 정책·위임장·한도 때문에 무인으로는 결제할 수 없는 차단 사유 접두사.
pub const HEADLESS_BLOCKED_PREFIX: &str = "HEADLESS_BLOCKED";
/// 같은 상대에게 같은 금액을 방금 결제해 잠시 막은 사유 접두사. 차단 창이 지나면 다시 실행한다.
pub const HEADLESS_REPEAT_PREFIX: &str = "HEADLESS_BLOCKED_REPEAT";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerRulesFile {
    pub v: u32,
    /// 전체 일시정지. 켜져 있으면 데몬은 어떤 규칙도 실행하지 않는다.
    #[serde(default)]
    pub paused: bool,
    pub rules: Vec<WorkerRule>,
}

impl Default for WorkerRulesFile {
    fn default() -> Self {
        Self {
            v: WORKER_RULES_VERSION,
            paused: false,
            rules: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub chain_id: u64,
    pub trigger: WorkerTrigger,
    pub target: WorkerTarget,
    /// 건당 최대 결제액(USDC 십진 문자열). 견적이 넘으면 서명 없이 건너뛴다.
    pub max_price_usdc: String,
    pub notify: NotifyPolicy,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memo: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkerTrigger {
    Interval { every_secs: u64 },
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum WorkerHttpMethod {
    Get,
    Post,
}

impl WorkerHttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkerTarget {
    Service {
        service_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<WorkerHttpMethod>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<serde_json::Value>,
    },
    Url {
        url: String,
        method: WorkerHttpMethod,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<serde_json::Value>,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NotifyPolicy {
    Always,
    OnChange,
    ErrorOnly,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerRunTrigger {
    Scheduled,
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerRunStatus {
    Ok,
    SkippedPrice,
    PausedLocked,
    Blocked,
    Uncertain,
    Error,
}

impl WorkerRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::SkippedPrice => "skipped_price",
            Self::PausedLocked => "paused_locked",
            Self::Blocked => "blocked",
            Self::Uncertain => "uncertain",
            Self::Error => "error",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerRunRecord {
    pub run_id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub chain_id: u64,
    pub trigger: WorkerRunTrigger,
    pub started_at: u64,
    pub finished_at: u64,
    pub status: WorkerRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_usdc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted_usdc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement_tx: Option<String>,
    /// 응답 본문 SHA-256(소문자 hex 64자). 변경 감지에만 쓰고 본문 자체는 저장하지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_sha256: Option<String>,
    #[serde(default)]
    pub changed: bool,
    #[serde(default)]
    pub should_notify: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub detail: String,
}

/// 실행 기록 링 버퍼. 인덱스 0이 가장 최근 실행이다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerRunsFile {
    pub v: u32,
    pub runs: Vec<WorkerRunRecord>,
    /// 규칙별 마지막 완료 시각. 링 버퍼(100건)에서 밀려나도 긴 주기 규칙이 조기 재실행되지 않게 보존한다.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub last_finished: std::collections::BTreeMap<String, u64>,
    /// 서명을 보냈지만 결과를 아직 남기지 못한 실행.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub in_flight: Vec<WorkerRunStart>,
    /// 규칙별 연속 불명 횟수.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub unsettled: std::collections::BTreeMap<String, UnsettledStreak>,
}

impl Default for WorkerRunsFile {
    fn default() -> Self {
        Self {
            v: WORKER_RUNS_VERSION,
            runs: Vec::new(),
            last_finished: std::collections::BTreeMap::new(),
            in_flight: Vec::new(),
            unsettled: std::collections::BTreeMap::new(),
        }
    }
}

impl WorkerRunsFile {
    /// 같은 규칙의 직전 실행 상태와 직전 성공 본문 해시(최신순 목록 기준).
    pub fn previous_for(&self, rule_id: &str) -> (Option<WorkerRunStatus>, Option<&str>) {
        let mut mine = self.runs.iter().filter(|r| r.rule_id == rule_id);
        let prev_status = mine.next().map(|r| r.status);
        let prev_ok_sha = self
            .runs
            .iter()
            .filter(|r| r.rule_id == rule_id && r.status == WorkerRunStatus::Ok)
            .find_map(|r| r.body_sha256.as_deref());
        (prev_status, prev_ok_sha)
    }

    /// 규칙별 마지막 완료 시각(데몬 재시작 시 즉시 실행 여부 판정용). 잠금 보류는 세지 않는다.
    pub fn last_finished_by_rule(&self) -> std::collections::BTreeMap<String, u64> {
        let mut out = self.last_finished.clone();
        for r in self
            .runs
            .iter()
            .filter(|r| r.status != WorkerRunStatus::PausedLocked)
        {
            let slot = out.entry(r.rule_id.clone()).or_insert(r.finished_at);
            *slot = (*slot).max(r.finished_at);
        }
        out
    }
}

/// 실행 결과로 `(changed, should_notify)`를 정한다.
/// `changed`는 성공 응답 본문이 직전 성공과 달라졌을 때만 참이다.
pub fn evaluate_change_and_notify(
    policy: NotifyPolicy,
    status: WorkerRunStatus,
    body_sha256: Option<&str>,
    prev_ok_sha256: Option<&str>,
    prev_status: Option<WorkerRunStatus>,
) -> (bool, bool) {
    let body_changed =
        status == WorkerRunStatus::Ok && body_sha256.is_some() && body_sha256 != prev_ok_sha256;
    let status_changed = prev_status != Some(status);
    let should_notify = match policy {
        NotifyPolicy::Always => true,
        NotifyPolicy::OnChange => body_changed || status_changed,
        NotifyPolicy::ErrorOnly => matches!(
            status,
            WorkerRunStatus::Blocked
                | WorkerRunStatus::Uncertain
                | WorkerRunStatus::Error
                | WorkerRunStatus::PausedLocked
        ),
    };
    (body_changed, should_notify)
}

#[cfg(test)]
mod inflight_tests;
#[cfg(test)]
mod tests;
