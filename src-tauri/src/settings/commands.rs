// 설정 Tauri 커맨드 — 조회·다중 창 편집 병합·앱 관리 필드 갱신.

use super::validate::{
    preserved_legacy_auto_for, preserved_legacy_auto_unchanged, preserved_unknown_for,
    validate_for_save,
};
use super::{
    normalized_chain_id, read_settings, read_settings_for_update, save_settings, ChainLimits,
    Settings,
};
use crate::chain::{chain_by_id, BASE_SEPOLIA};
use crate::i18n::ts;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// 현재 설정을 반환한다.
#[tauri::command]
pub(crate) fn get_settings() -> Settings {
    let _guard = super::settings_guard();
    read_settings().for_form()
}

/// 설정 파일이 존재하지만 읽거나 파싱할 수 없는 상태인지 반환한다(경고 배너 표시용).
/// `read_settings_for_update` 와 같은 판정 기준을 사용한다.
#[tauri::command]
pub(crate) fn settings_file_broken() -> bool {
    read_settings_for_update().is_none()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsEdit {
    pub form: Settings,
    pub changed: Vec<String>,
    #[serde(alias = "base_chain_id")]
    pub base_chain_id: u64,
}

#[tauri::command]
pub(crate) fn set_settings(settings: Settings, password: Option<String>) -> Result<(), String> {
    let password = password.map(Zeroizing::new);
    let permit = crate::finance::wallet_mutation()?;
    let legacy_auto = read_settings_for_update()
        .map(|cur| preserved_legacy_auto_unchanged(&cur, &settings))
        .unwrap_or_default();
    let settings = validate_for_save(settings, &BTreeMap::new(), &legacy_auto)?;
    let change =
        crate::seal::change::SealChange::begin(&permit).map_err(|_| crate::seal::gate::BLOCKED)?;
    if !legacy_auto.is_empty()
        && preserved_legacy_auto_unchanged(change.source(), &settings) != legacy_auto
    {
        return Err(crate::seal::STALE.into());
    }
    save_change(&permit, change, settings, password)
}

fn save_change(
    permit: &crate::finance::FinancePermit<'_>,
    mut change: crate::seal::change::SealChange,
    mut settings: Settings,
    password: Option<Zeroizing<String>>,
) -> Result<(), String> {
    preserve_managed(&mut settings, change.source());
    settings.stamp_owner();
    change.settings(&settings)?;
    let keys = change.signing_keys(password)?;
    change.commit(permit, keys.as_ref(), || {
        let _guard = super::settings_guard();
        preserve_managed(
            &mut settings,
            &read_settings_for_update().ok_or(crate::seal::STALE)?,
        );
        save_settings(&settings)
    })?;
    // RPC 주소가 바뀌었을 수 있으므로 기존 커넥션과 Multicall3 확인 결과를 버린다.
    crate::rpc_pool::invalidate_all();
    crate::worker::reconcile();
    Ok(())
}

fn is_limit_field(k: &str) -> bool {
    matches!(
        k,
        "single_usdc"
            | "daily_usdc"
            | "single_eth"
            | "daily_eth"
            | "auto_approve_usdc"
            | "auto_daily_usdc"
    )
}

fn read_limit_field<'a>(src: &'a ChainLimits, field: &str) -> Option<&'a str> {
    match field {
        "single_usdc" => Some(&src.single_usdc),
        "daily_usdc" => Some(&src.daily_usdc),
        "single_eth" => Some(&src.single_eth),
        "daily_eth" => Some(&src.daily_eth),
        "auto_approve_usdc" => Some(&src.auto_approve_usdc),
        "auto_daily_usdc" => Some(&src.auto_daily_usdc),
        _ => None,
    }
}

fn apply_limit_field(dst: &mut ChainLimits, field: &str, value: &str) {
    match field {
        "single_usdc" => dst.single_usdc = value.to_string(),
        "daily_usdc" => dst.daily_usdc = value.to_string(),
        "single_eth" => dst.single_eth = value.to_string(),
        "daily_eth" => dst.daily_eth = value.to_string(),
        "auto_approve_usdc" => dst.auto_approve_usdc = value.to_string(),
        "auto_daily_usdc" => dst.auto_daily_usdc = value.to_string(),
        _ => {}
    }
}

/// 검증된 원본에 편집한 필드만 병합한다.
#[tauri::command]
pub(crate) fn save_settings_edit(
    edit: SettingsEdit,
    password: Option<String>,
) -> Result<(), String> {
    let password = password.map(Zeroizing::new);
    let permit = crate::finance::wallet_mutation()?;
    let change =
        crate::seal::change::SealChange::begin(&permit).map_err(|_| crate::seal::gate::BLOCKED)?;
    let mut cur = change.source().clone();
    cur.prepare_edit(&edit.form)?;
    let merged = merge_edit(&cur, &edit.form, &edit.changed, edit.base_chain_id)?;
    let preserved = preserved_unknown_for(&cur, merged.chain_id, &edit.changed);
    let legacy_auto = preserved_legacy_auto_for(&cur, merged.chain_id, &edit.changed);
    save_change(
        &permit,
        change,
        validate_for_save(merged, &preserved, &legacy_auto)?,
        password,
    )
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
            "설정을 연 뒤 다른 창에서 네트워크가 바뀌었습니다. 저장하지 않았습니다 — 설정을 닫았다 다시 열어 주십시오.",
            "The network was changed in another window after you opened Settings. Nothing was saved — close and reopen Settings."
        )
        .into());
    }
    let cur_hydrated = cur.clone().hydrated();
    let bad = || ts!("설정을 합치지 못했습니다.", "Couldn't merge the settings").to_string();
    let mut out = serde_json::to_value(cur).map_err(|_| bad())?;
    let src = serde_json::to_value(form).map_err(|_| bad())?;
    let (Some(o), Some(f)) = (out.as_object_mut(), src.as_object()) else {
        return Err(bad());
    };
    for k in changed {
        // 한도 필드·체인별 한도 키는 아래에서 체인 단위로 병합한다.
        if k == "limits_by_chain" || k.starts_with("limits:") || is_limit_field(k) {
            continue;
        }
        // 알 수 없는 키는 무시한다.
        if k != "wallet_owner" && o.contains_key(k) {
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
    // 체인별 한도는 디스크의 최신 상태를 기준으로 수정된 체인·칸만 반영해 교차 전파와 타 창 덮어쓰기를 막는다.
    merged.limits_by_chain = cur_hydrated.limits_by_chain;
    let form_top = form.top_limits();
    let target_key = normalized_chain_id(merged.chain_id).to_string();
    for k in changed {
        if let Some(rest) = k.strip_prefix("limits:") {
            if let Some((cid_str, field)) = rest.split_once(':') {
                if let Some(cid) = cid_str
                    .parse::<u64>()
                    .ok()
                    .filter(|&id| chain_by_id(id).is_some())
                {
                    let src_lim = form.limits_by_chain.get(cid_str).cloned().or_else(|| {
                        (cid == normalized_chain_id(form.chain_id)).then(|| form_top.clone())
                    });
                    if let Some(val) = src_lim.as_ref().and_then(|l| read_limit_field(l, field)) {
                        let dst = merged
                            .limits_by_chain
                            .entry(cid_str.to_string())
                            .or_default();
                        apply_limit_field(dst, field, val);
                    }
                }
            }
        } else if let Some(val) = read_limit_field(&form_top, k) {
            let dst = merged
                .limits_by_chain
                .entry(target_key.clone())
                .or_default();
            apply_limit_field(dst, k, val);
        }
    }
    let active_limits = merged.limits_for(merged.chain_id);
    merged.apply_top_limits(&active_limits);
    Ok(merged)
}

/// 앱 관리 필드(자동 시작·업데이트 확인·언어)를 `from` 에서 복사한다.
pub(super) fn preserve_managed(settings: &mut Settings, from: &Settings) {
    settings.autostart = from.autostart;
    settings.auto_check_update = from.auto_check_update;
    settings.lang = from.lang.clone();
    settings.fiat = from.fiat.clone();
}
