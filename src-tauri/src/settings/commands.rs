// 설정 Tauri 커맨드 — 조회·검증·다중 창 편집 병합·앱 관리 필드 갱신.

use super::{read_settings, read_settings_for_update, save_settings, Settings};
use crate::chain::{chain_by_id, BASE_SEPOLIA};
use crate::i18n::ts;
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};

/// 현재 설정을 반환한다.
#[tauri::command]
pub(crate) fn get_settings() -> Settings {
    read_settings()
}

/// 설정 파일이 존재하지만 읽거나 파싱할 수 없는 상태인지 반환한다(경고 배너 표시용).
/// `read_settings_for_update` 와 같은 판정 기준을 사용한다.
#[tauri::command]
pub(crate) fn settings_file_broken() -> bool {
    read_settings_for_update().is_none()
}

/// 시작 시 업데이트 자동 확인 토글(앱 관리 필드, 즉시 저장).
#[tauri::command]
pub(crate) fn set_auto_check_update(enabled: bool) -> Result<(), String> {
    let mut s = read_settings_for_update().ok_or(ts!(
        "설정 파일을 읽지 못해서 저장하지 않았어요",
        "Couldn't read the settings file, so nothing was saved."
    ))?;
    s.auto_check_update = enabled;
    save_settings(&s)
}

/// 화면 언어를 변경하고 즉시 저장한다. 저장 실패 시 메모리 언어도 변경하지 않는다.
#[tauri::command]
pub(crate) fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let parsed = crate::i18n::parse(&lang);
    let mut s = read_settings_for_update().ok_or_else(|| {
        crate::i18n::ts!(
            ts!(
                "설정 파일을 읽지 못해서 저장하지 않았어요",
                "Couldn't read the settings file, so nothing was saved."
            ),
            "Couldn't read the settings file, so nothing was saved."
        )
        .to_string()
    })?;
    s.lang = Some(crate::i18n::code(parsed).to_string());
    save_settings(&s)?;
    crate::i18n::set(parsed);
    // 시작 시 생성된 트레이 메뉴를 새 언어로 갱신한다.
    crate::tray::retitle(&app);
    Ok(())
}

/// 현재 화면 언어 코드("ko"/"en")를 반환한다.
#[tauri::command]
pub(crate) fn get_lang() -> String {
    crate::i18n::code(crate::i18n::lang()).to_string()
}

/// 설정 값을 검증한 뒤 저장한다.
#[tauri::command]
pub(crate) fn set_settings(mut settings: Settings) -> Result<(), String> {
    // 체인을 먼저 검증하고, 요청에 포함된 체인의 USDC decimals 기준으로 한도를 검증한다.
    let dec = chain_by_id(settings.chain_id)
        .ok_or(ts!(
            "지원하지 않는 체인입니다",
            "That chain isn't supported"
        ))?
        .usdc_decimals;
    // 음수 입력을 거부해 U256 언더플로나 비정상 한도를 차단한다(0 은 무제한).
    parse_usdc_nonneg(&settings.single_usdc, dec).map_err(|_| {
        ts!(
            "단일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.daily_usdc, dec).map_err(|_| {
        ts!(
            "일일 USDC 한도가 올바르지 않습니다 (음수 불가)",
            "The daily USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.single_eth).map_err(|_| {
        ts!(
            "단일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The per-payment ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_eth_nonneg(&settings.daily_eth).map_err(|_| {
        ts!(
            "일일 ETH 한도가 올바르지 않습니다 (음수 불가)",
            "The daily ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    parse_usdc_nonneg(&settings.auto_approve_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 한도가 올바르지 않습니다 (음수 불가)",
            "The autopay limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    settings.auto_lock_mins.trim().parse::<u64>().map_err(|_| {
        ts!(
            "자동 잠금(분)은 정수로 입력하세요",
            "Auto-lock minutes must be a whole number"
        )
        .to_string()
    })?;
    let rpc = settings.rpc_url.trim();
    if !(rpc.is_empty() || rpc.starts_with("http://") || rpc.starts_with("https://")) {
        return Err(ts!(
            "RPC 주소는 http(s):// 로 시작해야 합니다",
            "An RPC address has to start with http:// or https://"
        )
        .into());
    }
    // 프론트 폼에 없는 앱 관리 필드는 디스크 값을 보존한다.
    preserve_managed(&mut settings, &read_settings());
    save_settings(&settings)
}

/// 설정 화면에서 변경된 필드(`changed`)만 현재 디스크 값에 병합해 저장한다.
/// 다중 창 동시 편집 시 수정하지 않은 필드가 덮어쓰이는 것을 막기 위해 메인 스레드 커맨드에서 병합한다.
/// `chain_id` 를 바꾸지 않았는데 그사이 다른 창이 체인을 바꿨으면 저장을 거절하고,
/// 기존 파일이 손상돼 읽지 못하면 폼 전체로 덮어써 복구한다.
#[tauri::command]
pub(crate) fn save_settings_edit(
    form: Settings,
    changed: Vec<String>,
    base_chain_id: u64,
) -> Result<(), String> {
    let Some(cur) = read_settings_for_update() else {
        return set_settings(form);
    };
    let merged = merge_edit(&cur, &form, &changed, base_chain_id)?;
    set_settings(merged)
}

/// `save_settings_edit` 의 순수 병합 함수.
pub(super) fn merge_edit(
    cur: &Settings,
    form: &Settings,
    changed: &[String],
    base_chain_id: u64,
) -> Result<Settings, String> {
    let changed_chain = changed.iter().any(|k| k == "chain_id");
    let changed_rpc = changed.iter().any(|k| k == "rpc_url");
    if !changed_chain && cur.chain_id != base_chain_id {
        return Err(ts!(
            "설정을 연 뒤 다른 창에서 네트워크가 바뀌었어요. 저장하지 않았습니다 — 설정을 닫았다 다시 열어 주세요.",
            "The network was changed in another window after you opened Settings. Nothing was saved — close and reopen Settings."
        )
        .into());
    }
    let bad = || ts!("설정을 합치지 못했어요", "Couldn't merge the settings").to_string();
    let mut out = serde_json::to_value(cur).map_err(|_| bad())?;
    let src = serde_json::to_value(form).map_err(|_| bad())?;
    let (Some(o), Some(f)) = (out.as_object_mut(), src.as_object()) else {
        return Err(bad());
    };
    for k in changed {
        // 알 수 없는 키는 무시한다.
        if o.contains_key(k) {
            if let Some(v) = f.get(k) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    let mut merged: Settings = serde_json::from_value(out).map_err(|_| bad())?;
    // 체인이 실제로 바뀌면 커스텀 RPC 도 새 체인의 폼 값을 따라가도록 맞춰 체인 간 RPC 혼용을 막는다.
    if changed_chain && cur.chain_id != form.chain_id {
        merged.rpc_url = form.rpc_url.clone();
    }
    // 지원 종료된 체인 설정이면 Base Sepolia 로 정규화하고, 새 RPC 를 지정하지 않았으면 비운다.
    if chain_by_id(cur.chain_id).is_none() {
        if !changed_chain {
            merged.chain_id = BASE_SEPOLIA.chain_id;
        }
        if !changed_rpc {
            merged.rpc_url.clear();
        }
    }
    Ok(merged)
}

/// 앱 관리 필드(자동 시작·업데이트 확인·언어)를 `from` 에서 복사한다.
pub(super) fn preserve_managed(settings: &mut Settings, from: &Settings) {
    settings.autostart = from.autostart;
    settings.auto_check_update = from.auto_check_update;
    settings.lang = from.lang.clone();
}
