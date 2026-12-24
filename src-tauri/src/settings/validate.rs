// 설정 저장 전 체인별 한도·자동 잠금·RPC 검증과 미확인 한도 보존 규칙.

use super::{ChainLimits, Settings, SUPPORTED_CHAIN_IDS};
use crate::chain::chain_by_id;
use crate::i18n::ts;
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use std::collections::BTreeMap;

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
            "건당 USDC 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the per-payment USDC limit"
        )
        .to_string()
    })?;
    let daily_usdc = parse_usdc_nonneg(&limits.daily_usdc, dec).map_err(|_| {
        ts!(
            "하루 USDC 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the daily USDC limit"
        )
        .to_string()
    })?;
    let single_eth = parse_eth_nonneg(&limits.single_eth).map_err(|_| {
        ts!(
            "건당 ETH 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the per-payment ETH limit"
        )
        .to_string()
    })?;
    let daily_eth = parse_eth_nonneg(&limits.daily_eth).map_err(|_| {
        ts!(
            "하루 ETH 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the daily ETH limit"
        )
        .to_string()
    })?;
    // 자율 결제 한도 0은 비활성(항상 비밀번호 승인)이므로 메인넷에서도 허용한다.
    let auto = parse_usdc_nonneg(&limits.auto_approve_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the autopay limit"
        )
        .to_string()
    })?;
    let auto_daily = parse_usdc_nonneg(&limits.auto_daily_usdc, dec).map_err(|_| {
        ts!(
            "자율 결제 하루 한도는 0 이상의 숫자로 입력해 주십시오",
            "Enter a number of 0 or more for the daily autopay limit"
        )
        .to_string()
    })?;
    // 소액 반복 결제가 하루 한도 전체를 소진하지 않도록 자율 결제에는 별도 하루 한도를 요구한다.
    if !auto.is_zero() && auto_daily.is_zero() {
        return Err(ts!(
            "자율 결제를 켜려면 자율 결제 하루 한도를 0보다 크게 입력해 주십시오",
            "To turn on autopay, set a daily autopay limit above 0"
        )
        .into());
    }
    if !auto.is_zero() && auto_daily < auto {
        return Err(ts!(
            "자율 결제 하루 한도는 자율 결제 건당 한도 이상이어야 합니다",
            "The daily autopay limit has to be at least the per-payment autopay limit"
        )
        .into());
    }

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
