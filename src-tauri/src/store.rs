// 공용 저장 유틸 — 로컬 데이터 경로(`~/.kura`, 기존 `~/.jigap` 호환), 단일 인스턴스 잠금, 원자적 파일 쓰기, 시간 헬퍼.

use crate::i18n::{tf, ts};
use crate::policy;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// `app.lock` 획득 시 프로세스 수명 동안 데이터 폴더를 고정해 실행 중 경로 갈라짐을 막는다.
static PINNED_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn pin_data_dir(dir: PathBuf) {
    let _ = PINNED_DIR.set(dir);
}

/// 활성 데이터 디렉터리 경로를 반환한다(`policy::data_dir_in` 기준: 신규 `~/.kura`, 기존 `~/.jigap` 호환).
pub(crate) fn data_dir() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(dir) = test_dir::get() {
        return Ok(dir);
    }
    if let Some(dir) = PINNED_DIR.get() {
        return Ok(dir.clone());
    }
    let home = dirs::home_dir().ok_or(ts!(
        "홈 폴더를 찾지 못했습니다",
        "Couldn't find your home folder"
    ))?;
    Ok(policy::data_dir_in(&home))
}

/// 화면·안내 문구에 표시할 현재 데이터 폴더 짧은 경로(`~/.kura` 또는 `~/.jigap`).
pub(crate) fn data_dir_label() -> &'static str {
    data_dir()
        .ok()
        .map_or("~/.kura", |dir| policy::data_dir_label(&dir))
}

#[tauri::command]
pub(crate) fn get_data_dir_label() -> &'static str {
    data_dir_label()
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
        "경로에 상위 폴더가 없습니다",
        "That path has no parent folder"
    ))?;
    fs::create_dir_all(dir)
        .map_err(|e| tf!("폴더를 만들지 못했습니다: {e}", "Couldn't create the folder: {e}"))?;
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
    fs::rename(&tmp, path).map_err(|e| tf!("파일을 바꾸지 못했습니다: {e}", "Couldn't replace the file: {e}"))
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
            "경로에 상위 폴더가 없습니다",
            "That path has no parent folder"
        )
        .into())
    })?;
    fs::create_dir_all(dir).map_err(|e| {
        not(tf!(
            "폴더를 만들지 못했습니다: {e}",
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
        .map_err(|e| not(tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}")))?;
    if replace {
        fs::rename(&tmp, path)
            .map_err(|e| not(tf!("파일을 바꾸지 못했습니다: {e}", "Couldn't replace the file: {e}")))?;
    } else {
        let linked = fs::hard_link(&tmp, path);
        let _ = fs::remove_file(&tmp);
        linked.map_err(|e| {
            not(if e.kind() == std::io::ErrorKind::AlreadyExists {
                ts!("이미 파일이 있습니다", "The file already exists").into()
            } else {
                tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}")
            })
        })?;
    }
    #[cfg(test)]
    if fault == fault::Fail::NotDurable {
        return Err(DurableError::NotDurable("주입된 실패".into()));
    }
    fs::File::open(dir).and_then(|d| d.sync_all()).map_err(|e| {
        DurableError::NotDurable(tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}"))
    })
}

/// 테스트용 스레드 로컬 지갑 디렉터리 오버라이드.
/// 스레드 단위로 격리되므로 동기 코드 경로 테스트에서 병렬 간섭 없이 임시 폴더를 사용한다.
#[cfg(test)]
pub(crate) mod test_dir {
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local!(static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) });

    pub(crate) fn get() -> Option<PathBuf> {
        DIR.with(|d| d.borrow().clone())
    }

    pub(crate) struct Guard(pub(crate) PathBuf, Option<PathBuf>);

    impl Drop for Guard {
        fn drop(&mut self) {
            crate::integrity::clear_cache_for_dir(&self.0);
            crate::checkpoint_key::clear_cache_for_dir(&self.0);
            crate::seal::forget_test_dir(&self.0);
            crate::secure_store::clear_dir(&self.0);
            crate::session::clear_test_dir(&self.0);
            crate::history::clear_recent_test_dir(&self.0);
            crate::finance::FINANCE_GATE.clear_test_dir(&self.0);
            DIR.with(|d| {
                let mut cur = d.borrow_mut();
                if cur.as_ref() == Some(&self.0) {
                    *cur = self.1.take();
                }
            });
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
        let prev = DIR.with(|d| d.borrow_mut().replace(dir.clone()));
        Guard(dir, prev)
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
        .map_err(|e| tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}"))?;
    // 기존 파일이 남아 있어 create 시 mode가 무시된 경우에도 0600을 보장한다.
    let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    f.write_all(bytes)
        .map_err(|e| tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}"))
}

#[cfg(not(unix))]
fn write_file_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}"))
}

pub(crate) fn write_json<T: Serialize>(path: PathBuf, value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| tf!("데이터를 변환하지 못했습니다: {e}", "Couldn't serialize the data: {e}"))?;
    write_atomic(&path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(matches!(
            create_durable(&path, b"second"),
            Err(DurableError::NotWritten(_))
        ));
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

    #[test]
    fn data_dir_label_reflects_active_folder_name() {
        let _kura = test_dir::use_temp("label-kura");
        assert_eq!(get_data_dir_label(), "~/.kura");
        let base = std::env::temp_dir().join(format!("kura-label-legacy-{}", std::process::id()));
        let leg = base.join(".jigap");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&leg).unwrap();
        assert_eq!(policy::data_dir_label(&leg), "~/.jigap");
        let _ = fs::remove_dir_all(&base);
    }
}
