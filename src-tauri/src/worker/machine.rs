// 워커 데몬 실행 판정과 크래시 백오프 — 입출력 없는 순수 상태 머신이다.
// 멈춤 사유는 우선순위가 정해져 있고, 연속 비정상 종료는 2·4·8초 뒤 최대 3회만 다시 띄운다.

use crate::policy::worker::{WorkerRule, WorkerTrigger};
use std::time::{Duration, Instant};

pub(super) const MAX_CRASH_RETRIES: u32 = 3;
/// 이만큼 버틴 뒤의 비정상 종료는 연속 실패로 세지 않는다.
pub(super) const HEALTHY_UPTIME_SECS: u64 = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StopReason {
    Stopped,
    Paused,
    Locked,
    IntegrityBroken { error: String },
    KeyMissing,
    BinaryMissing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Desired {
    Stop(StopReason),
    WantRun,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DaemonState {
    #[default]
    Stopped,
    Paused,
    Locked,
    IntegrityBroken,
    KeyMissing,
    BinaryMissing,
    Running,
    Backoff,
    Failed,
}

impl DaemonState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Paused => "paused",
            Self::Locked => "locked",
            Self::IntegrityBroken => "integrity_broken",
            Self::KeyMissing => "key_missing",
            Self::BinaryMissing => "binary_missing",
            Self::Running => "running",
            Self::Backoff => "backoff",
            Self::Failed => "failed",
        }
    }
}

/// 매 주기 판정 입력. 앞 조건이 이미 멈춤을 정하면 뒤 값은 채우지 않아도 된다.
#[derive(Clone, Debug)]
pub(super) struct Inputs {
    pub(super) exiting: bool,
    pub(super) locked: bool,
    pub(super) needs_setup: bool,
    /// `(paused, 이번 체인의 켜진 주기 규칙 수)`. 무결성 실패는 `Err`.
    pub(super) rules: Result<(bool, usize), String>,
    pub(super) key_ready: bool,
    pub(super) binary: bool,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            exiting: false,
            locked: false,
            needs_setup: false,
            rules: Ok((false, 0)),
            key_ready: false,
            binary: false,
        }
    }
}

/// 이번 체인에서 켜진 주기 규칙 수(수동 규칙은 데몬이 실행하지 않는다).
pub(super) fn active_interval_rules(rules: &[WorkerRule], chain_id: u64) -> usize {
    rules
        .iter()
        .filter(|r| {
            r.enabled
                && r.chain_id == chain_id
                && matches!(r.trigger, WorkerTrigger::Interval { .. })
        })
        .count()
}

/// 우선순위 순으로 멈춤 사유를 고른다. 모두 통과해야만 데몬을 띄운다.
pub(super) fn evaluate_desired(i: &Inputs) -> Desired {
    use StopReason::*;
    let stop = if i.exiting {
        Stopped
    } else if i.locked {
        Locked
    } else if i.needs_setup {
        Stopped
    } else {
        match &i.rules {
            Err(error) => IntegrityBroken {
                error: error.clone(),
            },
            Ok((true, _)) => Paused,
            Ok((false, 0)) => Stopped,
            Ok(_) if !i.key_ready => KeyMissing,
            Ok(_) if !i.binary => BinaryMissing,
            Ok(_) => return Desired::WantRun,
        }
    };
    Desired::Stop(stop)
}

pub(super) fn state_of(reason: &StopReason) -> DaemonState {
    match reason {
        StopReason::Stopped => DaemonState::Stopped,
        StopReason::Paused => DaemonState::Paused,
        StopReason::Locked => DaemonState::Locked,
        StopReason::IntegrityBroken { .. } => DaemonState::IntegrityBroken,
        StopReason::KeyMissing => DaemonState::KeyMissing,
        StopReason::BinaryMissing => DaemonState::BinaryMissing,
    }
}

/// 재시작 `attempt`(1부터)의 대기: 2초 · 4초 · 8초.
pub(super) fn backoff_delay(attempt: u32) -> Duration {
    Duration::from_secs(1u64 << attempt.clamp(1, 6))
}

/// 연속 실패 계수와 다음 재시도 시각.
#[derive(Debug, Default)]
pub(super) struct Backoff {
    pub(super) failures: u32,
    pub(super) retry_at: Option<Instant>,
    pub(super) failed: bool,
}

impl Backoff {
    /// 비정상 종료를 기록한다. 다시 띄울 수 있으면 재시도 시각, 한도를 넘었으면 `None`.
    pub(super) fn on_crash(&mut self, uptime: Duration, now: Instant) -> Option<Instant> {
        if uptime.as_secs() >= HEALTHY_UPTIME_SECS {
            self.failures = 0;
        }
        self.failures += 1;
        if self.failures > MAX_CRASH_RETRIES {
            self.failed = true;
            self.retry_at = None;
            return None;
        }
        let at = now + backoff_delay(self.failures);
        self.retry_at = Some(at);
        Some(at)
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}
