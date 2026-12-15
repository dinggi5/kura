// 공용 저장 유틸 — ~/.jigap 경로, 단일 인스턴스 잠금, 원자적 파일 쓰기, 시간 헬퍼.

use crate::i18n::{tf, ts};
use crate::policy;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// ~/.jigap 디렉터리 경로를 반환한다(`policy::JIGAP_DIR_NAME` 기준).
pub(crate) fn jigap_dir() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(dir) = test_dir::get() {
        return Ok(dir);
    }
    let home = dirs::home_dir().ok_or(ts!(
        "홈 디렉터리를 찾을 수 없습니다",
        "Couldn't find your home folder"
    ))?;
    Ok(policy::jigap_dir_in(&home))
}

/// 데이터 폴더당 단일 프로세스 실행을 보장하는 OS 파일 잠금(flock).
/// 내부 Mutex는 프로세스 경계를 넘지 못하므로 중복 인스턴스의 장부·승인 경합을 막는다.
static APP_LOCK: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();

#[derive(Debug, PartialEq)]
pub(crate) enum AppLock {
    /// 잠금 획득 성공.
    Held,
    /// 다른 프로세스가 보유 중.
    Busy,
    /// 잠금 파일 생성·획득 불가(결제는 차단하되 조회용 기동은 허용).
    Unavailable,
}

/// 이 프로세스가 데이터 폴더 잠금을 보유 중인지 반환한다.
pub(crate) fn app_lock_held() -> bool {
    APP_LOCK.get().is_some()
}

/// 데이터 폴더 잠금을 획득한다. 업데이트 재시작 시 구 프로세스 종료를 기다리기 위해 `wait` 동안 재시도한다.
pub(crate) fn hold_app_lock(wait: std::time::Duration) -> AppLock {
    let Ok(dir) = jigap_dir() else {
        return AppLock::Unavailable;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return AppLock::Unavailable;
    }
    let (verdict, file) = lock_at(&dir.join("app.lock"), wait);
    if let Some(f) = file {
        let _ = APP_LOCK.set(f);
    }
    verdict
}

/// 지정 경로에 OS 파일 잠금을 시도한다.
fn lock_at(path: &std::path::Path, wait: std::time::Duration) -> (AppLock, Option<std::fs::File>) {
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
    else {
        return (AppLock::Unavailable, None);
    };
    let until = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return (AppLock::Held, Some(file)),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(std::fs::TryLockError::WouldBlock) => return (AppLock::Busy, None),
            Err(std::fs::TryLockError::Error(_)) => return (AppLock::Unavailable, None),
        }
    }
}

/// 현재 유닉스 시각(초).
pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// UTC 기준 에포크 일수(일일 한도 리셋용).
pub(crate) fn current_day() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0)
}

/// 원자적 쓰기용 고유 임시 파일 경로(PID + 단조 시퀀스).
/// 동시 작성자가 같은 임시 파일을 덮어써 내용이 섞이는 것을 막는다.
fn unique_tmp(path: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()))
}

/// 임시 파일에 0600 권한으로 기록한 뒤 rename으로 원자 교체한다(디렉터리는 0700).
/// 쓰기 전에 권한을 좁혀 임시 파일이 느슨한 umask로 노출되는 창을 없앤다.
pub(crate) fn write_atomic(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or(ts!(
        "경로에 부모 디렉터리가 없습니다",
        "That path has no parent folder"
    ))?;
    fs::create_dir_all(dir)
        .map_err(|e| tf!("디렉터리 생성 실패: {e}", "Couldn't create the folder: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // 쓰기 전 디렉터리 권한을 0700으로 제한한다.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(test)]
    if fault::take_atomic() {
        return Err("주입된 원자 쓰기 실패".into());
    }
    let tmp = unique_tmp(path);
    write_file_private(&tmp, bytes)?;
    fs::rename(&tmp, path).map_err(|e| tf!("파일 교체 실패: {e}", "Couldn't replace the file: {e}"))
}

/// 내구성 있는 원자적 쓰기 실패 구분.
#[derive(Debug)]
pub(crate) enum DurableError {
    /// 대상 파일이 교체되지 않음(기존 내용 유지).
    NotWritten(String),
    /// 파일 교체 후 디렉터리 fsync 실패(전원 장애 시 롤백 가능).
    NotDurable(String),
}

/// `write_atomic`에 파일·디렉터리 `sync_all`을 추가해 전원 장애 시에도 기록을 보존한다.
/// 한도 예약 등 자금 이동 직전의 핵심 기록에만 사용하며, 디렉터리 fsync 실패는 호출자가 롤백할 수 있도록 `NotDurable`로 구분한다.
pub(crate) fn write_atomic_durable(path: &PathBuf, bytes: &[u8]) -> Result<(), DurableError> {
    write_durable(path, bytes, true)
}

/// 대상 파일이 없을 때만 내구성 있게 생성한다(신규 지갑 생성·가져오기 전용).
/// `hard_link`를 사용해 존재 여부 확인과 파일 생성을 원자적으로 수행해 기존 지갑 덮어쓰기를 방지한다.
pub(crate) fn create_durable(path: &PathBuf, bytes: &[u8]) -> Result<(), DurableError> {
    write_durable(path, bytes, false)
}

fn write_durable(path: &PathBuf, bytes: &[u8], replace: bool) -> Result<(), DurableError> {
    let not = |e: String| DurableError::NotWritten(e);
    let dir = path.parent().ok_or_else(|| {
        not(ts!(
            "경로에 부모 디렉터리가 없습니다",
            "That path has no parent folder"
        )
        .into())
    })?;
    fs::create_dir_all(dir).map_err(|e| {
        not(tf!(
            "디렉터리 생성 실패: {e}",
            "Couldn't create the folder: {e}"
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(test)]
    let fault = fault::take();
    #[cfg(test)]
    if fault == fault::Fail::NotWritten {
        return Err(not("주입된 실패".into()));
    }
    let tmp = unique_tmp(path);
    write_file_private(&tmp, bytes).map_err(not)?;
    fs::File::open(&tmp)
        .and_then(|f| f.sync_all())
        .map_err(|e| not(tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}")))?;
    if replace {
        fs::rename(&tmp, path)
            .map_err(|e| not(tf!("파일 교체 실패: {e}", "Couldn't replace the file: {e}")))?;
    } else {
        let linked = fs::hard_link(&tmp, path);
        let _ = fs::remove_file(&tmp);
        linked.map_err(|e| {
            not(if e.kind() == std::io::ErrorKind::AlreadyExists {
                ts!("이미 파일이 있어요", "The file already exists").into()
            } else {
                tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}")
            })
        })?;
    }
    #[cfg(test)]
    if fault == fault::Fail::NotDurable {
        return Err(DurableError::NotDurable("주입된 실패".into()));
    }
    fs::File::open(dir).and_then(|d| d.sync_all()).map_err(|e| {
        DurableError::NotDurable(tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))
    })
}

/// 테스트용 스레드 로컬 지갑 디렉터리 오버라이드.
/// 스레드 단위로 격리되므로 동기 코드 경로 테스트에서 병렬 간섭 없이 임시 폴더를 사용한다.
#[cfg(test)]
pub(crate) mod test_dir {
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local!(static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) });

    pub(super) fn get() -> Option<PathBuf> {
        DIR.with(|d| d.borrow().clone())
    }

    pub(crate) struct Guard(pub(crate) PathBuf);

    impl Drop for Guard {
        fn drop(&mut self) {
            DIR.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 현재 스레드의 지갑 폴더를 임시 디렉터리로 지정한다.
    pub(crate) fn use_temp(tag: &str) -> Guard {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kura-test-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
        Guard(dir)
    }
}

/// 테스트용 일회성 디스크 실패 주입기(스레드 로컬).
#[cfg(test)]
pub(crate) mod fault {
    use std::cell::Cell;

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub(crate) enum Fail {
        None,
        NotWritten,
        NotDurable,
    }

    thread_local!(static NEXT: Cell<Fail> = const { Cell::new(Fail::None) });
    thread_local!(static NEXT_ATOMIC: Cell<bool> = const { Cell::new(false) });

    /// 현재 스레드의 다음 durable 쓰기 1회를 지정한 오류로 실패시킨다.
    pub(crate) fn next(f: Fail) {
        NEXT.with(|c| c.set(f));
    }

    pub(super) fn take() -> Fail {
        NEXT.with(|c| c.replace(Fail::None))
    }

    /// 현재 스레드의 다음 `write_atomic` 1회를 실패시킨다.
    pub(crate) fn fail_next_atomic() {
        NEXT_ATOMIC.with(|c| c.set(true));
    }

    pub(super) fn take_atomic() -> bool {
        NEXT_ATOMIC.with(|c| c.replace(false))
    }
}

/// 임시 파일을 0600 권한으로 생성해 기록한다(생성 후 chmod 사이의 노출 창 제거).
#[cfg(unix)]
fn write_file_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))?;
    // 기존 파일이 남아 있어 create 시 mode가 무시된 경우에도 0600을 보장한다.
    let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    f.write_all(bytes)
        .map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))
}

#[cfg(not(unix))]
fn write_file_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| tf!("파일 저장 실패: {e}", "Couldn't save the file: {e}"))
}

pub(crate) fn write_json<T: Serialize>(path: PathBuf, value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| tf!("직렬화 실패: {e}", "Couldn't serialize the data: {e}"))?;
    write_atomic(&path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잠금 보유 중에는 두 번째 시도가 Busy를 반환하고, 해제 후 다시 획득된다.
    #[test]
    fn second_app_lock_is_busy_until_the_first_lets_go() {
        let dir = std::env::temp_dir().join(format!("kura-applock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.lock");
        let (a, held) = lock_at(&path, std::time::Duration::ZERO);
        assert_eq!(a, AppLock::Held);
        let (b, _) = lock_at(&path, std::time::Duration::from_millis(300));
        assert_eq!(b, AppLock::Busy);
        drop(held);
        let (c, _) = lock_at(&path, std::time::Duration::ZERO);
        assert_eq!(c, AppLock::Held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 동시 원자적 쓰기에서도 파일 내용이 섞이지 않아야 한다.
    #[test]
    fn concurrent_atomic_writes_never_mix() {
        let dir = std::env::temp_dir().join(format!("kura-test-race-{}", std::process::id()));
        let path = dir.join("wallet.enc");
        let a = vec![b'a'; 256 * 1024];
        let b = vec![b'b'; 64 * 1024];
        for _ in 0..40 {
            let (p1, p2) = (path.clone(), path.clone());
            let (a1, b1) = (a.clone(), b.clone());
            let t1 = std::thread::spawn(move || {
                for _ in 0..5 {
                    let _ = write_atomic(&p1, &a1);
                }
            });
            let t2 = std::thread::spawn(move || {
                for _ in 0..5 {
                    let _ = write_atomic(&p2, &b1);
                }
            });
            t1.join().unwrap();
            t2.join().unwrap();
            let got = fs::read(&path).unwrap();
            assert!(got == a || got == b, "섞인 내용: len={}", got.len());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    // create_durable은 기존 파일을 덮어쓰지 않고 임시 파일도 남기지 않는다.
    #[test]
    fn create_durable_never_replaces() {
        let dir = std::env::temp_dir().join(format!("kura-create-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("wallet.enc");
        create_durable(&path, b"first").unwrap();
        assert!(matches!(create_durable(&path, b"second"), Err(DurableError::NotWritten(_))));
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    // 원자적 쓰기의 내용 교체, 임시 파일 정리, 0600/0700 권한을 검증한다.
    #[test]
    fn write_atomic_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kura-test-{}", std::process::id()));
        let path = dir.join("atomic.json");
        write_atomic(&path, b"one").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fmode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            let dmode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(fmode, 0o600, "파일 권한 0600");
            assert_eq!(dmode, 0o700, "디렉터리 권한 0700");
        }
        let _ = fs::remove_dir_all(dir);
    }
}
