// 긴급 잠금 — 활성화 시 모든 송금과 서명을 차단한다.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::session::SessionKey;
use crate::store::{jigap_dir, write_json};

#[derive(Serialize, Deserialize, Default)]
struct LockState {
    locked: bool,
}

fn lock_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("lock.json"))
}

/// 긴급 잠금 상태를 읽는다.
/// 파일이 없으면 해제, 파일이 존재하지만 읽거나 파싱할 수 없으면 안전 측(잠금)으로 실패한다.
pub(crate) fn read_lock() -> bool {
    lock_path().map(|p| lock_at(&p)).unwrap_or(true)
}

fn lock_at(path: &std::path::Path) -> bool {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str::<LockState>(&s)
            .map(|l| l.locked)
            .unwrap_or(true),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// 긴급 잠금 상태를 반환한다.
#[tauri::command]
pub(crate) fn is_locked() -> bool {
    read_lock()
}

/// 긴급 잠금을 전환한다.
/// 잠금 시 자율 결제 세션 키를 메모리에서 즉시 소멸시키고, 저장 후 트레이 아이콘을 갱신한다.
#[tauri::command]
pub(crate) fn set_locked(
    app: tauri::AppHandle,
    locked: bool,
    session: tauri::State<'_, SessionKey>,
) -> Result<(), String> {
    if locked {
        if let Ok(mut g) = session.0.lock() {
            *g = None;
        }
    }
    write_lock_at(&lock_path()?, locked)?;
    crate::tray::refresh_icon(&app);
    Ok(())
}

/// 잠금 상태를 기록한다. 경로에 일반 파일이 아닌 항목(디렉터리 등)이 있으면
/// 이름 변경으로 치운 뒤 기록해 잠금 해제가 영구 차단되지 않도록 한다.
fn write_lock_at(path: &std::path::Path, locked: bool) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        let aside = path.with_extension(format!("broken.{}", crate::store::now_secs()));
        fs::rename(path, aside).map_err(|e| e.to_string())?;
    }
    write_json(path.to_path_buf(), &LockState { locked })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_state_default_is_unlocked() {
        assert!(!LockState::default().locked);
    }

    // 파일 부재는 해제, 손상된 파일은 잠금으로 처리한다.
    #[test]
    fn missing_is_unlocked_broken_is_locked() {
        let dir = std::env::temp_dir().join(format!("kura-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("lock.json");
        assert!(!lock_at(&p));
        fs::write(&p, r#"{"locked":false}"#).unwrap();
        assert!(!lock_at(&p));
        fs::write(&p, r#"{"locked":true}"#).unwrap();
        assert!(lock_at(&p));
        fs::write(&p, r#"{"lock"#).unwrap();
        assert!(lock_at(&p));
        let _ = fs::remove_dir_all(&dir);
    }

    // 경로에 디렉터리가 있어도 잠금으로 읽고 쓰기 시 치운 뒤 복구한다.
    #[test]
    fn directory_in_place_can_be_unlocked() {
        let dir = std::env::temp_dir().join(format!("kura-lockdir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = dir.join("lock.json");
        fs::create_dir_all(p.join("inside")).unwrap();
        assert!(lock_at(&p));
        write_lock_at(&p, false).unwrap();
        assert!(!lock_at(&p));
        write_lock_at(&p, true).unwrap();
        assert!(lock_at(&p));
        let _ = fs::remove_dir_all(&dir);
    }
}
