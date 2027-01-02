// Windows 로그인 자동 시작 — HKCU\...\Run 레지스트리에 따옴표로 감싼 실행 경로를 직접 기록한다.
//
// `auto-launch 0.5`는 경로를 따옴표 없이 기록해 사용자 폴더에 공백이 있으면 경로 해석 오류·하이재킹(CWE-428) 위험이 있다.
// 이 모듈은 `"<exe>" --background` 형식을 강제하고, 작업 관리자 StartupApproved 상태와 기존 미인용 항목의 자동 갱신까지 처리한다.

use std::path::Path;

#[cfg(windows)]
use crate::autostart::OsAutostartState;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};

#[cfg(windows)]
const RUN_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const APPROVED_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
#[cfg(windows)]
const APPROVED_ENABLED: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
#[cfg(windows)]
const MAX_VALUE_BYTES: u32 = 65_536;

/// `\\?\C:\...` verbatim 접두사만 벗긴 일반 로컬 경로 문자열을 반환한다.
/// UNC 네트워크 경로, 제어문자, 큰따옴표가 든 경로는 레지스트리 명령 깨짐·원격 실행을 막기 위해 거부한다.
fn clean_local_exe(exe: &Path) -> Result<String, String> {
    let raw = exe
        .to_str()
        .ok_or_else(|| "invalid executable path".to_string())?
        .trim();
    if raw.is_empty()
        || raw.starts_with(r"\\?\UNC\")
        || raw.starts_with(r"\\?\unc\")
        || (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\"))
    {
        return Err("unsupported executable path".to_string());
    }
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let b = clean.as_bytes();
    let is_drive_abs = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    if !is_drive_abs || b.iter().any(|&c| c < 0x20 || c == 0x7f || c == b'"') {
        return Err("unsafe executable path".to_string());
    }
    Ok(clean.to_string())
}

/// Windows `Run` 레지스트리 값 문자열(`"<exe>" --background`)을 조립한다.
pub(crate) fn format_run_value(exe: &Path) -> Result<String, String> {
    let clean = clean_local_exe(exe)?;
    Ok(format!("\"{clean}\" {}", crate::appwin::BACKGROUND_ARG))
}

/// 작업 관리자 `StartupApproved\Run` 바이너리 값이 활성화 상태인지 판정한다.
/// Windows 규칙상 뒤 8바이트가 모두 0이면 활성, 타임스탬프가 채워져 있으면 사용자가 비활성화한 항목이다.
fn startup_approved_is_enabled(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 8 {
        return None;
    }
    Some(bytes[bytes.len() - 8..].iter().all(|&b| b == 0))
}

fn norm_win_path(s: &str) -> String {
    let s = s.trim().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
}

/// 기존 `Run` 값이 현재 실행 파일과 같은 설치본을 가리키면서 따옴표나 `--background`가 빠져 있는지 확인한다.
pub(crate) fn run_value_needs_refresh(existing: &str, exe: &Path) -> bool {
    let Ok(want) = format_run_value(exe) else {
        return false;
    };
    let trimmed = existing.trim();
    if trimmed.eq_ignore_ascii_case(&want) {
        return false;
    }
    let Ok(clean) = clean_local_exe(exe) else {
        return false;
    };
    let target = norm_win_path(&clean);
    let bg_suffix = format!(" {}", crate::appwin::BACKGROUND_ARG).to_lowercase();
    let existing_exe = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split_once('"').map(|(p, _)| p).unwrap_or("")
    } else {
        let lower = trimmed.to_lowercase();
        if lower.ends_with(&bg_suffix) {
            &trimmed[..trimmed.len() - bg_suffix.len()]
        } else {
            trimmed
        }
    };
    !existing_exe.is_empty() && norm_win_path(existing_exe) == target
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(windows)]
struct RegKeyHandle(HKEY);

#[cfg(windows)]
impl Drop for RegKeyHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 이 래퍼만 핸들을 소유하며 한 번만 닫는다.
            unsafe { RegCloseKey(self.0) };
        }
    }
}

#[cfg(windows)]
fn open_hkcu(subkey: &str, sam: u32) -> Result<Option<RegKeyHandle>, String> {
    let subkey_w = wide(subkey);
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: subkey_w는 호출 동안 유효한 NUL 종료 UTF-16 문자열이다.
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, sam, &mut handle) };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if rc != ERROR_SUCCESS {
        return Err(format!("registry open error {rc}"));
    }
    Ok(Some(RegKeyHandle(handle)))
}

#[cfg(windows)]
fn create_hkcu(subkey: &str, sam: u32) -> Result<RegKeyHandle, String> {
    let subkey_w = wide(subkey);
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: subkey_w는 호출 동안 유효한 NUL 종료 UTF-16 문자열이다.
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, std::ptr::null(),
            REG_OPTION_NON_VOLATILE, sam, std::ptr::null(), &mut handle, std::ptr::null_mut(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(format!("registry create error {rc}"));
    }
    Ok(RegKeyHandle(handle))
}

#[cfg(windows)]
fn query_raw_value(
    key: &RegKeyHandle,
    name: &str,
) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, String> {
    let name_w = wide(name);
    let mut kind: REG_VALUE_TYPE = 0;
    let mut len: u32 = 0;
    // SAFETY: 크기 조회 호출 — 버퍼 포인터가 NULL이므로 길이를 len에만 기록한다.
    let rc = unsafe {
        RegQueryValueExW(key.0, name_w.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut len)
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if rc != ERROR_SUCCESS {
        return Err(format!("registry query size error {rc}"));
    }
    if len == 0 || len > MAX_VALUE_BYTES {
        return Ok(None);
    }
    let mut buf = vec![0u8; len as usize];
    let mut out_len = len;
    // SAFETY: buf는 out_len 바이트만큼 쓰기 가능하다.
    let rc = unsafe {
        RegQueryValueExW(key.0, name_w.as_ptr(), std::ptr::null(), &mut kind, buf.as_mut_ptr(), &mut out_len)
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if rc != ERROR_SUCCESS {
        return Err(format!("registry query error {rc}"));
    }
    buf.truncate(out_len as usize);
    Ok(Some((kind, buf)))
}

#[cfg(windows)]
fn read_run_string(app_name: &str) -> Result<Option<String>, String> {
    let Some(key) = open_hkcu(RUN_SUBKEY, KEY_READ)? else {
        return Ok(None);
    };
    let Some((kind, buf)) = query_raw_value(&key, app_name)? else {
        return Ok(None);
    };
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return Ok(None);
    }
    let mut u16s: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    while u16s.last() == Some(&0) {
        u16s.pop();
    }
    Ok(Some(String::from_utf16_lossy(&u16s)))
}

#[cfg(windows)]
pub(crate) fn os_state(app_name: &str) -> Result<OsAutostartState, String> {
    if read_run_string(app_name)?.is_none() {
        return Ok(OsAutostartState::Missing);
    }
    let approved = open_hkcu(APPROVED_SUBKEY, KEY_READ)
        .ok()
        .flatten()
        .and_then(|k| query_raw_value(&k, app_name).ok().flatten())
        .filter(|(kind, _)| *kind == REG_BINARY)
        .and_then(|(_, bytes)| startup_approved_is_enabled(&bytes));
    if approved == Some(false) {
        Ok(OsAutostartState::DisabledByUser)
    } else {
        Ok(OsAutostartState::Enabled)
    }
}

#[cfg(windows)]
fn write_run_value(app_name: &str, exe: &Path, reset_approved: bool) -> Result<(), String> {
    let val = format_run_value(exe)?;
    let key = create_hkcu(RUN_SUBKEY, KEY_SET_VALUE)?;
    let name_w = wide(app_name);
    let val_w = wide(&val);
    let byte_len = u32::try_from(val_w.len() * 2).map_err(|_| "path too long".to_string())?;
    // SAFETY: name_w·val_w 모두 NUL 종료 UTF-16이며 byte_len은 val_w의 바이트 길이와 같다.
    let rc = unsafe { RegSetValueExW(key.0, name_w.as_ptr(), 0, REG_SZ, val_w.as_ptr().cast(), byte_len) };
    if rc != ERROR_SUCCESS {
        return Err(format!("registry write error {rc}"));
    }
    if reset_approved {
        if let Ok(Some(approved)) = open_hkcu(APPROVED_SUBKEY, KEY_SET_VALUE) {
            // SAFETY: APPROVED_ENABLED는 고정 12바이트 정적 배열이다.
            let _ = unsafe {
                RegSetValueExW(approved.0, name_w.as_ptr(), 0, REG_BINARY, APPROVED_ENABLED.as_ptr(), APPROVED_ENABLED.len() as u32)
            };
        }
    }
    Ok(())
}

#[cfg(windows)]
fn delete_value_in(subkey: &str, app_name: &str) -> Result<(), String> {
    let Some(key) = open_hkcu(subkey, KEY_SET_VALUE)? else {
        return Ok(());
    };
    let name_w = wide(app_name);
    // SAFETY: name_w는 호출 동안 유효한 NUL 종료 UTF-16 문자열이다.
    let rc = unsafe { RegDeleteValueW(key.0, name_w.as_ptr()) };
    if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry delete error {rc}"))
    }
}

#[cfg(windows)]
pub(crate) fn os_set(app_name: &str, enabled: bool, reset_approved: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        write_run_value(app_name, &exe, reset_approved)
    } else {
        delete_value_in(RUN_SUBKEY, app_name)
    }
}

#[cfg(windows)]
pub(crate) fn os_needs_background_refresh(app_name: &str) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    read_run_string(app_name)
        .ok()
        .flatten()
        .is_some_and(|existing| run_value_needs_refresh(&existing, &exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_local_exe_and_rejects_unsafe_paths() {
        let spaced = Path::new(r"C:\Users\John Doe\AppData\Local\Kura\kura.exe");
        assert_eq!(
            format_run_value(spaced).unwrap(),
            r#""C:\Users\John Doe\AppData\Local\Kura\kura.exe" --background"#
        );
        let verbatim = Path::new(r"\\?\C:\Program Files\Kura\kura.exe");
        assert_eq!(
            format_run_value(verbatim).unwrap(),
            r#""C:\Program Files\Kura\kura.exe" --background"#
        );
        for bad in [
            "",
            r"\\server\share\kura.exe",
            r"\\?\UNC\server\share\kura.exe",
            r#"C:\Kura\"bad"\kura.exe"#,
            "C:\\Kura\\bad\n.exe",
        ] {
            assert!(format_run_value(Path::new(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn detects_unquoted_or_argless_run_values_for_same_exe_only() {
        let exe = Path::new(r"C:\Users\John Doe\AppData\Local\Kura\kura.exe");
        assert!(run_value_needs_refresh(
            r"C:\Users\John Doe\AppData\Local\Kura\kura.exe --background",
            exe
        ));
        assert!(run_value_needs_refresh(
            r"C:\Users\John Doe\AppData\Local\Kura\kura.exe",
            exe
        ));
        assert!(run_value_needs_refresh(
            r#""C:\Users\John Doe\AppData\Local\Kura\kura.exe""#,
            exe
        ));
        assert!(!run_value_needs_refresh(
            r#""C:\Users\John Doe\AppData\Local\Kura\kura.exe" --background"#,
            exe
        ));
        assert!(!run_value_needs_refresh(
            r"C:\Other\kura.exe --background",
            exe
        ));
    }

    #[test]
    fn startup_approved_tail_bytes_decide_enabled() {
        assert_eq!(startup_approved_is_enabled(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), Some(true));
        assert_eq!(startup_approved_is_enabled(&[3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]), Some(false));
        assert_eq!(startup_approved_is_enabled(&[2, 0, 0]), None);
    }

    #[cfg(windows)]
    #[test]
    fn registry_round_trip_writes_quoted_command_windows() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = delete_value_in(RUN_SUBKEY, &self.0);
                let _ = delete_value_in(APPROVED_SUBKEY, &self.0);
            }
        }
        let name = format!("KuraTest.{:016x}", rand::random::<u64>());
        let _guard = Cleanup(name.clone());
        let exe = Path::new(r"C:\Users\John Doe\AppData\Local\Kura\kura.exe");
        assert_eq!(os_state(&name).unwrap(), OsAutostartState::Missing);
        write_run_value(&name, exe, true).unwrap();
        assert_eq!(os_state(&name).unwrap(), OsAutostartState::Enabled);
        assert_eq!(
            read_run_string(&name).unwrap().as_deref(),
            Some(r#""C:\Users\John Doe\AppData\Local\Kura\kura.exe" --background"#)
        );
        // 작업 관리자에서 비활성화한 항목은 DisabledByUser로 구분한다.
        if let Ok(Some(approved)) = open_hkcu(APPROVED_SUBKEY, KEY_SET_VALUE) {
            let name_w = wide(&name);
            let disabled: [u8; 12] = [0x03, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
            unsafe {
                RegSetValueExW(approved.0, name_w.as_ptr(), 0, REG_BINARY, disabled.as_ptr(), disabled.len() as u32);
            }
            assert_eq!(os_state(&name).unwrap(), OsAutostartState::DisabledByUser);
            write_run_value(&name, exe, false).unwrap();
            assert_eq!(os_state(&name).unwrap(), OsAutostartState::DisabledByUser);
            write_run_value(&name, exe, true).unwrap();
            assert_eq!(os_state(&name).unwrap(), OsAutostartState::Enabled);
        }
        delete_value_in(RUN_SUBKEY, &name).unwrap();
        assert_eq!(os_state(&name).unwrap(), OsAutostartState::Missing);
    }
}
