// 긴급 잠금은 결제나 비밀번호 검증이 끝나기를 기다리지 않는다. 이미 확인을 통과한 서명 공개의 기록 구간만 기다린다.

use crate::finance::{wallet_mutation, FINANCE_GATE};
use crate::store::{data_dir, write_json};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static LOCK_IO: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
struct LockState {
    locked: bool,
}

fn lock_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("lock.json"))
}

/// 긴급 잠금 상태를 파일에서 읽는다.
/// 파일이 없으면 해제, 존재하지만 읽거나 파싱할 수 없으면 안전 측(잠금)으로 실패한다.
fn lock_at(path: &Path) -> bool {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str::<LockState>(&s)
            .map(|l| l.locked)
            .unwrap_or(true),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

#[tauri::command]
pub(crate) fn is_locked() -> bool {
    FINANCE_GATE.is_emergency_locked() || lock_path().map_or(true, |p| lock_at(&p))
}

fn activate() -> Result<(), String> {
    FINANCE_GATE.set_emergency_locked(true);
    crate::session::clear();
    let res = {
        let _io = LOCK_IO.lock().unwrap_or_else(|e| e.into_inner());
        lock_path().and_then(|p| write_lock_at(&p, true))
    };
    // 잠금 파일을 디스크에 먼저 남긴 뒤 워커를 정리해 종료 대기 중 크래시해도 잠금이 풀리지 않게 한다.
    crate::worker::stop_for_lock();
    res
}

fn deactivate(epoch: u64) -> Result<(), String> {
    let _permit = wallet_mutation()?;
    let _io = LOCK_IO.lock().unwrap_or_else(|e| e.into_inner());
    if FINANCE_GATE.session_epoch() != epoch {
        return Err(crate::finance::GateError::SessionInvalidated.user_message());
    }
    write_lock_at(&lock_path()?, false)?;
    FINANCE_GATE
        .unlock_if_current(epoch)
        .map_err(|e| e.user_message())?;
    crate::worker::reconcile();
    Ok(())
}

/// 잠금 상태를 기록한다. 경로에 일반 파일이 아닌 항목(디렉터리 등)이 있으면
/// 내용물을 삭제하지 않고 이름 변경으로 치운 뒤 기록한다.
fn write_lock_at(path: &Path, locked: bool) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        let aside = path.with_extension(format!("broken.{}", crate::store::now_secs()));
        fs::rename(path, aside).map_err(|e| e.to_string())?;
    }
    write_json(path.to_path_buf(), &LockState { locked })
}

#[tauri::command]
pub(crate) fn set_locked(app: tauri::AppHandle, locked: bool) -> Result<(), String> {
    let result = if locked {
        activate()
    } else {
        deactivate(FINANCE_GATE.session_epoch())
    };
    crate::tray::refresh_icon(&app);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_file_parses_state_and_fails_closed_on_corruption() {
        let _dir = crate::store::test_dir::use_temp("lock");
        let p = lock_path().unwrap();
        assert!(!lock_at(&p));

        fs::write(&p, r#"{"locked":false}"#).unwrap();
        assert!(!lock_at(&p));

        for text in [r#"{"locked":true}"#, "{", ""] {
            fs::write(&p, text).unwrap();
            assert!(lock_at(&p));
        }

        write_lock_at(&p, false).unwrap();
        assert!(!lock_at(&p));

        fs::remove_file(&p).unwrap();
        fs::create_dir_all(p.join("inside")).unwrap();
        assert!(lock_at(&p));
        write_lock_at(&p, false).unwrap();
        assert!(!lock_at(&p));
    }

    #[test]
    fn failed_write_still_locks_and_unlock_checks_epoch_and_gate() {
        let _serial = crate::finance::TEST_GATE.blocking_lock();
        let _dir = crate::store::test_dir::use_temp("emergency-lock");
        let permit = FINANCE_GATE
            .try_enter(crate::finance::FinanceOp::AutoApproval)
            .unwrap();
        crate::store::fault::fail_next_atomic();
        assert!(activate().is_err());
        assert!(!lock_at(&lock_path().unwrap()));
        assert!(is_locked());
        assert!(FINANCE_GATE.validate_before_commit(&permit, true).is_err());
        // 진행 중인 금융 작업이 있으면 잠금 해제 불가.
        assert!(deactivate(FINANCE_GATE.session_epoch()).is_err());
        drop(permit);

        let stale = FINANCE_GATE.session_epoch();
        activate().unwrap();
        assert!(lock_at(&lock_path().unwrap()));
        // 중간에 다시 잠긴 경우 이전 세대의 해제는 거부된다.
        assert!(deactivate(stale).is_err());
        assert!(is_locked());

        deactivate(FINANCE_GATE.session_epoch()).unwrap();
        assert!(!is_locked());
        assert!(!lock_at(&lock_path().unwrap()));
    }
}
