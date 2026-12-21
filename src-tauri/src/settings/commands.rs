// 설정 Tauri 커맨드 — 조회·검증·다중 창 편집 병합·앱 관리 필드 갱신.

use super::{
    normalized_chain_id, read_settings, read_settings_for_update, save_settings, ChainLimits,
    Settings, SUPPORTED_CHAIN_IDS,
};
use crate::chain::{chain_by_id, BASE_SEPOLIA};
use crate::i18n::ts;
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use std::collections::BTreeMap;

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

/// 지정 체인의 결제·자율 한도를 검증한다. Base 메인넷에서는 4개 결제 한도의 0(무제한)을 거부한다.
pub(super) fn validate_chain_limits(chain_id: u64, limits: &ChainLimits) -> Result<(), String> {
    let chain = chain_by_id(chain_id).ok_or(ts!(
        "지원하지 않는 체인입니다",
        "That chain isn't supported"
    ))?;
    let dec = chain.usdc_decimals;
    // 음수 입력을 거부해 U256 언더플로나 비정상 한도를 차단한다.
    let single_usdc = parse_usdc_nonneg(&limits.single_usdc, dec).map_err(|_| {
        ts!(
            "건당 USDC 한도가 올바르지 않습니다 (음수는 쓸 수 없습니다)",
            "The per-payment USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    let daily_usdc = parse_usdc_nonneg(&limits.daily_usdc, dec).map_err(|_| {
        ts!(
            "하루 USDC 한도가 올바르지 않습니다 (음수는 쓸 수 없습니다)",
            "The daily USDC limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    let single_eth = parse_eth_nonneg(&limits.single_eth).map_err(|_| {
        ts!(
            "건당 ETH 한도가 올바르지 않습니다 (음수는 쓸 수 없습니다)",
            "The per-payment ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    let daily_eth = parse_eth_nonneg(&limits.daily_eth).map_err(|_| {
        ts!(
            "하루 ETH 한도가 올바르지 않습니다 (음수는 쓸 수 없습니다)",
            "The daily ETH limit isn't valid (no negatives)"
        )
        .to_string()
    })?;
    // 자율 결제 한도 0은 비활성(항상 비밀번호 승인)이므로 메인넷에서도 허용한다.
    parse_usdc_nonneg(&limits.auto_approve_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 한도가 올바르지 않습니다 (음수는 쓸 수 없습니다)",
            "The autopay limit isn't valid (no negatives)"
        )
        .to_string()
    })?;

    if !chain.testnet {
        if single_usdc.is_zero() {
            return Err(ts!(
                "Base 메인넷에서는 건당 USDC 한도를 0(무제한)으로 둘 수 없습니다",
                "Base Mainnet doesn't allow 0 (unlimited) for the per-payment USDC limit"
            )
            .into());
        }
        if daily_usdc.is_zero() {
            return Err(ts!(
                "Base 메인넷에서는 하루 USDC 한도를 0(무제한)으로 둘 수 없습니다",
                "Base Mainnet doesn't allow 0 (unlimited) for the daily USDC limit"
            )
            .into());
        }
        if single_eth.is_zero() {
            return Err(ts!(
                "Base 메인넷에서는 건당 ETH 한도를 0(무제한)으로 둘 수 없습니다",
                "Base Mainnet doesn't allow 0 (unlimited) for the per-payment ETH limit"
            )
            .into());
        }
        if daily_eth.is_zero() {
            return Err(ts!(
                "Base 메인넷에서는 하루 ETH 한도를 0(무제한)으로 둘 수 없습니다",
                "Base Mainnet doesn't allow 0 (unlimited) for the daily ETH limit"
            )
            .into());
        }
    }
    Ok(())
}

/// 설정 저장 전 체인·한도·자동 잠금·RPC 를 검증하고 체인별 한도 맵을 정규화한다.
/// `preserved_unknown` 에 포함된 미수정 비활성 체인의 미확인 한도는 기본값으로 완화하지 않고 그대로 보존한다.
pub(super) fn validate_for_save(
    mut settings: Settings,
    preserved_unknown: &BTreeMap<String, ChainLimits>,
) -> Result<Settings, String> {
    // 체인을 먼저 검증하고, 활성 체인의 최상위 폼 필드를 체인별 한도 맵과 동기화한다.
    let active_chain = chain_by_id(settings.chain_id).ok_or(ts!(
        "지원하지 않는 체인입니다",
        "That chain isn't supported"
    ))?;
    let active_key = active_chain.chain_id.to_string();
    let active_limits = settings.top_limits();
    validate_chain_limits(active_chain.chain_id, &active_limits)?;
    settings
        .limits_by_chain
        .insert(active_key.clone(), active_limits);

    let keys: Vec<String> = settings.limits_by_chain.keys().cloned().collect();
    for key in keys {
        let cid = key
            .parse::<u64>()
            .ok()
            .filter(|&id| chain_by_id(id).is_some())
            .ok_or(ts!(
                "지원하지 않는 체인입니다",
                "That chain isn't supported"
            ))?;
        // 기존·손상 파일에서 복구되지 않았고 사용자가 편집하지 않은 비활성 체인의 미확인 한도는
        // 기본값으로 완화하지 않고 미확인(차단) 상태를 그대로 유지한다.
        if key != active_key {
            if let Some(keep) = preserved_unknown.get(&key) {
                settings.limits_by_chain.insert(key, keep.clone());
                continue;
            }
        }
        if let Some(lim) = settings.limits_by_chain.get(&key) {
            validate_chain_limits(cid, lim)?;
        }
    }
    for id in SUPPORTED_CHAIN_IDS {
        let key = id.to_string();
        if let Some(keep) = preserved_unknown.get(&key) {
            settings
                .limits_by_chain
                .entry(key)
                .or_insert_with(|| keep.clone());
        } else {
            settings.limits_by_chain.entry(key).or_default();
        }
    }
    settings.auto_lock_mins.trim().parse::<u64>().map_err(|_| {
        ts!(
            "자동 잠금(분)은 정수로 입력하십시오",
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
    Ok(settings)
}

/// 편집하지 않은 비활성 체인 중 기존 상태가 미확인(`has_unknown`)인 항목을 수집한다.
pub(super) fn preserved_unknown_for(
    baseline: &Settings,
    active_chain_id: u64,
    changed: &[String],
) -> BTreeMap<String, ChainLimits> {
    let mut out = BTreeMap::new();
    for id in SUPPORTED_CHAIN_IDS {
        if id == active_chain_id {
            continue;
        }
        let prefix = format!("limits:{id}:");
        if changed.iter().any(|k| k.starts_with(&prefix)) {
            continue;
        }
        let lim = baseline.limits_for(id);
        if lim.has_unknown() {
            out.insert(id.to_string(), lim);
        }
    }
    out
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
    let permit = crate::finance::wallet_mutation()?;
    let settings = validate_for_save(settings, &BTreeMap::new())?;
    let change =
        crate::seal::change::SealChange::begin(&permit).map_err(|_| crate::seal::gate::BLOCKED)?;
    save_change(&permit, change, settings, password)
}

fn save_change(
    permit: &crate::finance::FinancePermit<'_>,
    mut change: crate::seal::change::SealChange,
    mut settings: Settings,
    password: Option<String>,
) -> Result<(), String> {
    preserve_managed(&mut settings, change.source());
    settings.stamp_owner();
    change.settings(&settings)?;
    let clear_session = change.relaxes_policy();
    let keys = change.signing_keys(password)?;
    change.commit(permit, keys.as_ref(), || {
        let _guard = super::settings_guard();
        preserve_managed(
            &mut settings,
            &read_settings_for_update().ok_or(crate::seal::STALE)?,
        );
        save_settings(&settings)
    })?;
    if clear_session {
        crate::session::clear();
    }
    Ok(())
}

fn is_limit_field(k: &str) -> bool {
    matches!(
        k,
        "single_usdc" | "daily_usdc" | "single_eth" | "daily_eth" | "auto_approve_usdc"
    )
}

fn read_limit_field<'a>(src: &'a ChainLimits, field: &str) -> Option<&'a str> {
    match field {
        "single_usdc" => Some(&src.single_usdc),
        "daily_usdc" => Some(&src.daily_usdc),
        "single_eth" => Some(&src.single_eth),
        "daily_eth" => Some(&src.daily_eth),
        "auto_approve_usdc" => Some(&src.auto_approve_usdc),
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
        _ => {}
    }
}

/// 검증된 원본에 편집한 필드만 병합한다.
#[tauri::command]
pub(crate) fn save_settings_edit(
    edit: SettingsEdit,
    password: Option<String>,
) -> Result<(), String> {
    let permit = crate::finance::wallet_mutation()?;
    let change =
        crate::seal::change::SealChange::begin(&permit).map_err(|_| crate::seal::gate::BLOCKED)?;
    let mut cur = change.source().clone();
    cur.prepare_edit(&edit.form)?;
    let merged = merge_edit(&cur, &edit.form, &edit.changed, edit.base_chain_id)?;
    let preserved = preserved_unknown_for(&cur, merged.chain_id, &edit.changed);
    save_change(
        &permit,
        change,
        validate_for_save(merged, &preserved)?,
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
