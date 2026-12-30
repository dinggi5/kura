use super::*;
use crate::store::test_dir;
use std::env;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;

const ROLE: &str = "KURA_APPLOCK_HELPER_ROLE";
const ROOT: &str = "KURA_APPLOCK_HELPER_ROOT";
const TIMEOUT: Duration = Duration::from_secs(4);

fn policy(wait_ms: u64) -> LockPolicy {
    LockPolicy {
        wait: Duration::from_millis(wait_ms),
        poll: Duration::from_millis(25),
    }
}

fn wait_until(label: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < TIMEOUT, "시간 초과: {label}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn signal(dir: &Path, name: &str) {
    fs::write(dir.join(name), []).unwrap();
}

fn wait_for(dir: &Path, name: &str) {
    wait_until(name, || dir.join(name).exists());
}

fn spawn(dir: &Path, role: &str) -> Child {
    Command::new(env::current_exe().unwrap())
        .args(["--exact", "app_lock::tests::lock_helper", "--nocapture"])
        .env(ROLE, role)
        .env(ROOT, dir)
        .env("HOME", dir)
        .env("KURA_TEST_HOME", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

struct Worker(Child);

impl Worker {
    fn start(dir: &Path, role: &str) -> Self {
        let worker = Self(spawn(dir, role));
        let status = if role == "old" || role == "restart" {
            "HELD"
        } else {
            "WAITING"
        };
        wait_for(dir, &format!("{role}.{status}"));
        worker
    }

    fn finish(&mut self) {
        wait_until("프로세스 종료", || {
            self.0.try_wait().unwrap().is_some_and(|status| {
                assert!(status.success(), "{status}");
                true
            })
        });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn lock_helper() {
    let Ok(role) = env::var(ROLE) else {
        return;
    };
    let dir = PathBuf::from(env::var_os(ROOT).unwrap());
    assert_eq!(dir.parent(), Some(env::temp_dir().as_path()));
    if role == "pinned_legacy" {
        let legacy = dir.join(".jigap");
        assert_eq!(data_dir().unwrap(), legacy);
        assert_eq!(crate::store::data_dir_label(), "~/.jigap");
        let report = acquire_with_policy(policy(0));
        assert_eq!(report.outcome, AppLockOutcome::Held);
        assert!(app_lock_held());
        // 실행 도중 ~/.kura/wallet.enc가 생겨도 이미 잠근 ~/.jigap 경로에 고정된다.
        let kura = dir.join(".kura");
        fs::create_dir_all(&kura).unwrap();
        fs::write(kura.join("wallet.enc"), "{}").unwrap();
        assert_eq!(crate::policy::data_dir_in(&dir), kura);
        assert_eq!(data_dir().unwrap(), legacy);
        assert_eq!(crate::store::data_dir_label(), "~/.jigap");
        signal(&dir, "pinned_legacy.OK");
        return;
    }
    let wallet = dir.join(".kura");
    assert_eq!(data_dir().unwrap(), wallet);
    let notify = |status: &str| signal(&dir, &format!("{role}.{status}"));
    if role == "old" || role == "restart" {
        assert!(!app_lock_held());
        let report = acquire_with_policy(policy(0));
        assert_eq!(report.outcome, AppLockOutcome::Held);
        assert_eq!(report.attempts, 1);
        assert!(app_lock_held());
        notify("HELD");
        if role == "restart" {
            // 새 프로세스가 잠금을 시도한 뒤 부모가 먼저 종료해야 인계가 검증된다.
            drop(spawn(&dir, "successor"));
            wait_for(&dir, "successor.WAITING");
        } else {
            wait_for(&dir, "exit");
        }
        return;
    }

    let wait = match role.as_str() {
        "timeout" => 180,
        "a" | "b" => 900,
        "new" | "successor" => 2500,
        _ => panic!("알 수 없는 역할: {role}"),
    };
    let (report, file) = lock_file_at(&wallet.join("app.lock"), policy(wait), |attempt| {
        if attempt == 1 {
            notify("WAITING");
        }
    });
    assert!(report.attempts > 1, "{report:?}");
    match report.outcome {
        AppLockOutcome::Held => {
            APP_LOCK.set(file.unwrap()).unwrap();
            notify("HELD");
            if role == "a" || role == "b" {
                wait_for(&dir, "release");
            }
        }
        AppLockOutcome::Busy => {
            assert!(file.is_none());
            assert!(report.elapsed >= Duration::from_millis(wait));
            notify("BUSY");
        }
        AppLockOutcome::Unavailable => panic!("{report:?}"),
    }
}

#[test]
fn l01_l02_waiter_acquires_in_one_call_after_clean_exit() {
    let dir = test_dir::use_temp("handover");
    let mut old = Worker::start(&dir.0, "old");
    let mut new = Worker::start(&dir.0, "new");
    signal(&dir.0, "exit");
    old.finish();
    new.finish();
    assert!(dir.0.join("new.HELD").exists());
}

#[test]
fn l03_abrupt_exit_releases_the_same_lock_file() {
    let dir = test_dir::use_temp("killed");
    let wallet = dir.0.join(".kura");
    let path = wallet.join("app.lock");
    fs::create_dir_all(&wallet).unwrap();
    // 잠금 보유 중 타 프로세스 쓰기는 Windows mandatory locking에 막히므로 획득 전 표식을 남긴다.
    fs::write(&path, b"keep").unwrap();
    let mut old = Worker::start(&dir.0, "old");
    let mut new = Worker::start(&dir.0, "new");
    old.0.kill().unwrap();
    wait_until("강제 종료", || old.0.try_wait().unwrap().is_some());
    new.finish();
    assert!(dir.0.join("new.HELD").exists());
    assert_eq!(fs::read(&path).unwrap(), b"keep");
}

#[test]
fn l04_holder_outlives_deadline() {
    let dir = test_dir::use_temp("deadline");
    let mut old = Worker::start(&dir.0, "old");
    let mut new = Worker::start(&dir.0, "timeout");
    new.finish();
    assert!(dir.0.join("timeout.BUSY").exists());
    assert!(old.0.try_wait().unwrap().is_none());
    signal(&dir.0, "exit");
    old.finish();
}

#[test]
fn l05_directory_is_unavailable() {
    let dir = test_dir::use_temp("directory");
    let path = dir.0.join("app.lock");
    fs::create_dir(&path).unwrap();
    let (report, file) = lock_file_at(&path, policy(0), |_| unreachable!());
    assert_eq!(report.outcome, AppLockOutcome::Unavailable);
    assert_eq!(report.attempts, 0);
    assert!(file.is_none());
    let report = acquire_app_lock_report();
    assert_eq!(report.outcome, AppLockOutcome::Unavailable);
    assert_eq!(report.attempts, 0);
    assert!(!app_lock_held());
}

#[test]
fn l06_direct_successor_does_not_inherit_the_lock() {
    let dir = test_dir::use_temp("restart");
    let mut parent = Worker::start(&dir.0, "restart");
    parent.finish();
    wait_for(&dir.0, "successor.HELD");
}

#[test]
fn l07_only_one_waiter_wins_after_exit() {
    let dir = test_dir::use_temp("race");
    let mut old = Worker::start(&dir.0, "old");
    let mut a = Worker::start(&dir.0, "a");
    let mut b = Worker::start(&dir.0, "b");
    assert!(a.0.try_wait().unwrap().is_none());
    assert!(b.0.try_wait().unwrap().is_none());
    signal(&dir.0, "exit");
    old.finish();
    let count = |status: &str| {
        ["a", "b"]
            .iter()
            .filter(|role| dir.0.join(format!("{role}.{status}")).exists())
            .count()
    };
    wait_until("경합 결과", || count("HELD") + count("BUSY") == 2);
    assert_eq!((count("HELD"), count("BUSY")), (1, 1));
    signal(&dir.0, "release");
    a.finish();
    b.finish();
}

#[test]
fn l09_stale_file_is_held_on_first_attempt() {
    let dir = test_dir::use_temp("stale");
    let path = dir.0.join("app.lock");
    fs::write(&path, b"stale").unwrap();
    let (report, file) = lock_file_at(&path, policy(0), |_| unreachable!());
    assert_eq!(report.outcome, AppLockOutcome::Held);
    assert_eq!(report.attempts, 1);
    assert!(file.is_some());
    drop(file);
    assert_eq!(fs::read(&path).unwrap(), b"stale");
}

#[test]
fn final_attempt_runs_even_when_callback_crosses_deadline() {
    let dir = test_dir::use_temp("final-try");
    let mut old = Worker::start(&dir.0, "old");
    let path = dir.0.join(".kura/app.lock");
    let (busy, _) = lock_file_at(&path, policy(0), |_| {});
    assert_eq!(busy.outcome, AppLockOutcome::Busy);
    assert_eq!(busy.attempts, 1);
    let (report, second) = lock_file_at(&path, policy(20), |attempt| {
        assert_eq!(attempt, 1);
        signal(&dir.0, "exit");
        old.finish();
        thread::sleep(Duration::from_millis(30));
    });
    assert_eq!(report.outcome, AppLockOutcome::Held);
    assert_eq!(report.attempts, 2);
    assert!(second.is_some());
}

#[test]
fn data_dir_stays_pinned_after_app_lock_when_kura_wallet_appears() {
    let dir = test_dir::use_temp("pin-legacy");
    let legacy = dir.0.join(".jigap");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("wallet.enc"), "{}").unwrap();
    let mut child = Worker(spawn(&dir.0, "pinned_legacy"));
    child.finish();
    assert!(dir.0.join("pinned_legacy.OK").exists());
}

#[cfg(unix)]
#[test]
fn lock_file_and_dir_enforce_private_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let dir = test_dir::use_temp("lock-perms");
    let nested = dir.0.join("fresh-data");
    assert!(ensure_private_dir(&nested));
    let dmode = fs::metadata(&nested).unwrap().permissions().mode() & 0o777;
    assert_eq!(dmode, 0o700);
    let lock_path = nested.join("app.lock");
    let (report, file) = lock_file_at(&lock_path, policy(0), |_| {});
    assert_eq!(report.outcome, AppLockOutcome::Held);
    assert!(file.is_some());
    let fmode = fs::metadata(&lock_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(fmode, 0o600);
}
