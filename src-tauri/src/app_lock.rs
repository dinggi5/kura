use crate::store::data_dir;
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
pub(crate) struct LockReport {
    pub(crate) outcome: AppLockOutcome,
    pub(crate) attempts: u32,
    pub(crate) elapsed: Duration,
}

pub(crate) fn app_lock_held() -> bool {
    APP_LOCK.get().is_some()
}

#[cfg(any(not(windows), test))]
pub(crate) fn acquire_app_lock_report() -> LockReport {
    acquire_with_policy(LockPolicy::default())
}

fn ensure_private_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    true
}

pub(crate) fn acquire_with_policy(policy: LockPolicy) -> LockReport {
    let start = Instant::now();
    let Some(dir) = data_dir().ok().filter(|dir| ensure_private_dir(dir)) else {
        return LockReport {
            outcome: AppLockOutcome::Unavailable,
            attempts: 0,
            elapsed: start.elapsed(),
        };
    };
    let (mut report, file) = lock_file_at(&dir.join("app.lock"), policy, |_| {});
    if let Some(file) = file {
        crate::store::pin_data_dir(dir);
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
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let Ok(file) = opts.open(path) else {
        return (report(AppLockOutcome::Unavailable, 0), None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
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
