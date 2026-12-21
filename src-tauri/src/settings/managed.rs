use super::{read_settings_for_update, save_settings};
use crate::i18n::ts;

/// 시작 시 업데이트 자동 확인 토글(앱 관리 필드, 즉시 저장).
#[tauri::command]
pub(crate) fn set_auto_check_update(enabled: bool) -> Result<(), String> {
    let _seal = crate::seal::gate::managed_guard()?;
    let _guard = super::settings_guard();
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해 저장하지 않았습니다.",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.auto_check_update = enabled;
    save_settings(&s)
}

/// 화면 언어를 변경하고 즉시 저장한다. 저장 실패 시 메모리 언어도 변경하지 않는다.
#[tauri::command]
pub(crate) fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let parsed = crate::i18n::parse(&lang);
    let _seal = crate::seal::gate::managed_guard()?;
    let _guard = super::settings_guard();
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해 저장하지 않았습니다.",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.lang = Some(crate::i18n::code(parsed).to_string());
    save_settings(&s)?;
    drop(_guard);
    drop(_seal);
    crate::i18n::set(parsed);
    crate::tray::retitle(&app);
    #[cfg(target_os = "macos")]
    crate::app_menu::refresh(&app);
    Ok(())
}

/// 현재 화면 언어 코드("ko"/"en")를 반환한다.
#[tauri::command]
pub(crate) fn get_lang() -> String {
    crate::i18n::code(crate::i18n::lang()).to_string()
}

/// 보조 통화를 바꾸고 즉시 저장한다. `None`·모르는 코드는 끄기로 저장한다.
#[tauri::command]
pub(crate) fn set_fiat(code: Option<String>) -> Result<(), String> {
    let _seal = crate::seal::gate::managed_guard()?;
    let _guard = super::settings_guard();
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해 저장하지 않았습니다.",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.fiat = crate::fiat::normalize(code.as_deref()).map(str::to_string);
    save_settings(&s)
}
