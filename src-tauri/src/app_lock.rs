use crate::store::jigap_dir;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

// 재시작 시에도 같은 파일에서 경쟁해야 하므로 삭제하지 않고 프로세스 종료까지 보유한다.
static APP_LOCK: OnceLock<File> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppLockOutcome {
    Held,
    Busy,
    Unavailable,
}

pub(crate) struct LockPolicy {
    pub(crate) wait: Duration,
    pub(crate) poll: Duration,
}

impl Default for LockPolicy {
    fn default() -> Self {
        Self {
            wait: Duration::from_secs(8),
            poll: Duration::from_millis(100),
        }
    }
}

#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code, reason = "시작 시 잠금 진단에 사용할 값"))]
pub(crate) struct LockReport {
    pub(crate) outcome: AppLockOutcome,
    pub(crate) attempts: u32,
    pub(crate) elapsed: Duration,
}

pub(crate) fn app_lock_held() -> bool {
    APP_LOCK.get().is_some()
}

pub(crate) fn acquire_app_lock() -> AppLockOutcome {
    acquire_app_lock_report().outcome
}

pub(crate) fn acquire_app_lock_report() -> LockReport {
    acquire_with_policy(LockPolicy::default())
}

pub(crate) fn acquire_with_policy(policy: LockPolicy) -> LockReport {
    let start = Instant::now();
    let Some(dir) = jigap_dir()
        .ok()
        .filter(|dir| fs::create_dir_all(dir).is_ok())
    else {
        return LockReport {
            outcome: AppLockOutcome::Unavailable,
            attempts: 0,
            elapsed: start.elapsed(),
        };
    };
    let (mut report, file) = lock_file_at(&dir.join("app.lock"), policy, |_| {});
    if let Some(file) = file {
        let _ = APP_LOCK.set(file);
    }
    report.elapsed = start.elapsed();
    report
}

pub(crate) fn lock_file_at(
    path: &Path,
    policy: LockPolicy,
    mut on_would_block: impl FnMut(u32),
) -> (LockReport, Option<File>) {
    let start = Instant::now();
    let report = |outcome, attempts| LockReport {
        outcome,
        attempts,
        elapsed: start.elapsed(),
    };
    let Ok(file) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
    else {
        return (report(AppLockOutcome::Unavailable, 0), None);
    };
    let waiting = Instant::now();
    let mut attempts = 0u32;
    loop {
        // 콜백이나 잠금 시도 중 기한이 지나도 기한 이후에 한 번은 시도한다.
        let final_try = waiting.elapsed() >= policy.wait;
        attempts = attempts.saturating_add(1);
        match file.try_lock() {
            Ok(()) => return (report(AppLockOutcome::Held, attempts), Some(file)),
            Err(TryLockError::Error(_)) => {
                return (report(AppLockOutcome::Unavailable, attempts), None);
            }
            Err(TryLockError::WouldBlock) => {
                on_would_block(attempts);
                if final_try {
                    return (report(AppLockOutcome::Busy, attempts), None);
                }
                let remaining = policy.wait.saturating_sub(waiting.elapsed());
                std::thread::sleep(policy.poll.min(remaining));
            }
        }
    }
}

#[cfg(test)]
#[path = "app_lock_tests.rs"]
mod tests;
