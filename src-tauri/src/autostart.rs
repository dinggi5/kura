// 로그인 시 자동 시작 관리 및 LaunchAgent 복구.
//
// 패키지 관리자 업데이트(`brew upgrade`·`reinstall`)가 LaunchAgent plist를 삭제할 수 있으므로
// 사용자 희망값(`settings.autostart`)을 별도로 저장해 시작 시 대조·복구한다.
// 앱 토글로 끄면 희망값도 함께 false로 기록되며, 시스템 설정의 로그인 항목 토글은 plist를 삭제하지 않는다.

use tauri::AppHandle;
#[cfg(not(windows))]
use tauri_plugin_autostart::ManagerExt;

use crate::settings::{read_settings_for_update, save_settings};

/// OS 자동 시작 항목의 실제 상태.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OsAutostartState {
    /// 등록 항목 자체가 없음(설치·패키지 관리자 업데이트로 삭제된 경우 포함).
    Missing,
    /// 등록되어 있고 OS에서 활성화됨.
    Enabled,
    /// 등록 항목은 있으나 사용자가 OS 설정(Windows 작업 관리자 등)에서 직접 비활성화함.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    DisabledByUser,
}

#[cfg(windows)]
fn os_state(app: &AppHandle) -> Result<OsAutostartState, String> {
    crate::autostart_win::os_state(&app.package_info().name)
}

#[cfg(not(windows))]
fn os_state(app: &AppHandle) -> Result<OsAutostartState, String> {
    app.autolaunch()
        .is_enabled()
        .map(|on| {
            if on {
                OsAutostartState::Enabled
            } else {
                OsAutostartState::Missing
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn os_set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    crate::autostart_win::os_set(&app.package_info().name, enabled, true)
}

#[cfg(not(windows))]
fn os_set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let l = app.autolaunch();
    if enabled { l.enable() } else { l.disable() }.map_err(|e| e.to_string())
}

#[cfg(windows)]
fn os_refresh(app: &AppHandle) -> Result<(), String> {
    crate::autostart_win::os_set(&app.package_info().name, true, false)
}

#[cfg(not(windows))]
fn os_refresh(app: &AppHandle) -> Result<(), String> {
    os_set(app, true)
}

/// 현재 OS 자동 시작 상태를 반환한다(희망값이 아닌 실제 OS 상태).
#[tauri::command]
pub(crate) fn get_autostart(app: AppHandle) -> Result<bool, String> {
    Ok(os_state(&app)? == OsAutostartState::Enabled)
}

#[tauri::command]
pub(crate) fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    // 희망값을 OS 변경보다 먼저 기록한다. 순서가 반대면 OS 비활성화 후 저장 실패 시
    // 희망값이 true로 남아 다음 실행의 reconcile이 자동 시작을 되살릴 수 있다.
    let _seal = crate::seal::gate::managed_guard()?;
    let _guard = crate::settings::settings_guard();
    let before = read_settings_for_update();
    if let Some(s) = &before {
        let mut next = s.clone();
        next.autostart = Some(enabled);
        let _ = save_settings(&next);
    }

    let result = os_set(&app, enabled);

    // OS 활성화가 실패하면 희망값을 이전 값으로 되돌려 다음 실행에서 의도치 않게 복구되지 않게 한다.
    if enabled && result.is_err() {
        if let Some(s) = before {
            let _ = save_settings(&s);
        }
    }

    // 설정 저장 실패는 무시하고 OS 반영 결과만 반환해 UI 토글이 실제 OS 상태와 일치하도록 한다.
    result
}

/// 기존 LaunchAgent plist가 현재 실행 파일과 같은 경로를 가리키면서 `--background` 인자만 빠져 있는지 확인한다.
/// 개발 빌드·DMG 임시 실행이 정식 앱의 자동 시작 경로를 덮어쓰지 않도록 경로 일치 시에만 갱신한다.
#[cfg(any(target_os = "macos", test))]
fn plist_needs_background_refresh(xml: &str, current_exe: &str) -> bool {
    !current_exe.is_empty()
        && xml.contains(&format!("<string>{current_exe}</string>"))
        && !xml.contains(&format!("<string>{}</string>", crate::appwin::BACKGROUND_ARG))
}

#[cfg(target_os = "macos")]
fn os_needs_background_refresh(app: &AppHandle) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    let (Some(home), Ok(exe)) = (dirs::home_dir(), std::env::current_exe().and_then(|p| p.canonicalize())) else {
        return false;
    };
    let path = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{}.plist", app.package_info().name));
    let exe_str = exe.display().to_string();
    std::fs::read_to_string(path).is_ok_and(|xml| plist_needs_background_refresh(&xml, &exe_str))
}

#[cfg(windows)]
fn os_needs_background_refresh(app: &AppHandle) -> bool {
    crate::autostart_win::os_needs_background_refresh(&app.package_info().name)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn os_needs_background_refresh(_app: &AppHandle) -> bool {
    false
}

/// 자동 시작 복구 여부를 판정한다.
/// 희망값이 명시적 `Some(true)`이고 OS 항목이 사라진(`Missing`) 경우에만 true를 반환한다.
/// 사용자가 OS에서 직접 비활성화한(`DisabledByUser`) 선택은 덮어쓰지 않는다.
fn should_restore(want: Option<bool>, state: OsAutostartState) -> bool {
    want == Some(true) && state == OsAutostartState::Missing
}

/// 기존에 켜져 있던 항목을 `--background`·따옴표 포함 최신 형식으로 1회 갱신할지 판정한다.
fn should_refresh_args(state: OsAutostartState, needs_refresh: bool) -> bool {
    state == OsAutostartState::Enabled && needs_refresh
}

/// 시작 시 OS 상태와 희망값을 동기화한다.
/// 희망값이 true이고 OS 항목이 사라져 있으면 복구하고, 활성 항목이 옛 형식이면 1회 갱신한다.
/// 사용자가 작업 관리자 등에서 직접 끈 항목(`DisabledByUser`)은 존중해 희망값을 false로 맞춘다.
/// 실패는 모두 무시해 자동 시작 오류가 앱 기동을 막지 않도록 한다.
pub(crate) fn reconcile(app: &AppHandle) {
    let Ok(cur) = os_state(app) else {
        // OS 상태 조회 실패 시 희망값을 덮어쓰지 않는다.
        return;
    };

    // 설정 파일이 손상돼 파싱할 수 없으면 덮어쓰지 않고 종료해 기존 한도·RPC·chain_id 유실을 막는다.
    let Ok(_seal) = crate::seal::gate::managed_guard() else {
        return;
    };
    let _guard = crate::settings::settings_guard();
    let Some(mut s) = read_settings_for_update() else {
        return;
    };

    if should_restore(s.autostart, cur) {
        if os_refresh(app).is_err() {
            // 복구 실패 시 희망값을 유지해 다음 실행에서 재시도한다.
            return;
        }
        s.autostart = Some(true);
    } else {
        if should_refresh_args(cur, os_needs_background_refresh(app)) {
            let _ = os_refresh(app);
        }
        s.autostart = Some(cur == OsAutostartState::Enabled);
    }

    let _ = save_settings(&s);
}

#[cfg(test)]
mod tests {
    use super::{
        plist_needs_background_refresh, should_refresh_args, should_restore, OsAutostartState,
    };

    // 희망값이 true인데 OS 항목이 사라진 경우 복구한다.
    #[test]
    fn restores_what_package_manager_wiped() {
        assert!(should_restore(Some(true), OsAutostartState::Missing));
    }

    // 사용자가 앱이나 OS 작업 관리자에서 끈 경우 복구하지 않는다.
    #[test]
    fn never_enables_what_user_did_not_want() {
        assert!(!should_restore(Some(false), OsAutostartState::Missing));
        assert!(!should_restore(Some(true), OsAutostartState::DisabledByUser));
        assert!(!should_restore(Some(false), OsAutostartState::DisabledByUser));
    }

    // 희망값이 미정(None)이면 복구하지 않는다.
    #[test]
    fn does_nothing_when_wish_unknown() {
        assert!(!should_restore(None, OsAutostartState::Missing));
        assert!(!should_restore(None, OsAutostartState::Enabled));
        assert!(!should_restore(None, OsAutostartState::DisabledByUser));
    }

    // 이미 켜져 있으면 복구 분기는 실행하지 않는다.
    #[test]
    fn no_op_when_already_on() {
        assert!(!should_restore(Some(true), OsAutostartState::Enabled));
        assert!(!should_restore(Some(false), OsAutostartState::Enabled));
    }

    // 기존 항목이 활성 상태이고 갱신 대상일 때만 1회 갱신한다.
    #[test]
    fn refreshes_only_when_enabled_and_missing_background_arg() {
        assert!(should_refresh_args(OsAutostartState::Enabled, true));
        assert!(!should_refresh_args(OsAutostartState::Enabled, false));
        assert!(!should_refresh_args(OsAutostartState::Missing, true));
        assert!(!should_refresh_args(OsAutostartState::DisabledByUser, true));
    }

    #[test]
    fn refreshes_only_matching_exe_without_background_arg() {
        let exe = "/Applications/Kura.app/Contents/MacOS/kura";
        let old = "<array><string>/Applications/Kura.app/Contents/MacOS/kura</string></array>";
        let updated = "<array><string>/Applications/Kura.app/Contents/MacOS/kura</string><string>--background</string></array>";
        assert!(plist_needs_background_refresh(old, exe));
        assert!(!plist_needs_background_refresh(updated, exe));
        assert!(!plist_needs_background_refresh(old, "/tmp/target/debug/kura"));
    }
}
