use crate::i18n::ts;
use crate::policy::{owner::deserialize_by_owner, WalletOwner};
use alloy::primitives::U256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// 전송 결과가 불명확하면 예약을 유지해야 하므로 자동으로 환불하지 않는다.
#[cfg_attr(not(test), allow(dead_code))]
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reservation {
    pub(crate) owner: WalletOwner,
    pub(crate) chain_id: u64,
    pub(crate) day: u64,
    pub(crate) is_usdc: bool,
    pub(crate) amount: U256,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerSpend {
    pub(crate) day: u64,
    pub(crate) usdc: String,
    pub(crate) eth: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) refunded: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyFloor {
    pub(crate) day: u64,
    pub(crate) usdc: String,
    pub(crate) eth: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpendFileV2 {
    pub(crate) v: u8,
    #[serde(deserialize_with = "deserialize_by_owner")]
    pub(crate) by_owner: BTreeMap<String, OwnerSpend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) legacy_floor: Option<LegacyFloor>,
}

fn invalid() -> String {
    ts!(
        "사용액 장부의 날짜나 금액, 파일 형식을 확인해 주세요.",
        "Check the dates, amounts and format of the spending ledger."
    )
    .into()
}

fn decimal(raw: &str) -> Result<U256, String> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    U256::from_str_radix(raw, 10).map_err(|_| invalid())
}

fn amounts(day: u64, usdc: &str, eth: &str, today: u64) -> Result<(U256, U256), String> {
    if day > today {
        return Err(invalid());
    }
    Ok((decimal(usdc)?, decimal(eth)?))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parse_spend_file(raw: &str, today: u64) -> Result<SpendFileV2, String> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| invalid())?;
    let obj = value.as_object().ok_or_else(invalid)?;
    if let Some(version) = obj.get("v") {
        let owners = value["by_owner"].as_object().ok_or_else(invalid)?;
        if version != 2
            || owners.values().any(|entry| !entry.is_object())
            || obj.get("legacy_floor").is_some_and(|v| !v.is_object())
        {
            return Err(invalid());
        }
        // 원문에서 다시 읽어 JSON 객체 변환 시 사라지는 중복 키도 검사한다.
        let mut file: SpendFileV2 = serde_json::from_str(raw).map_err(|_| invalid())?;
        for entry in file.by_owner.values() {
            amounts(entry.day, &entry.usdc, &entry.eth, today)?;
        }
        if let Some(floor) = &file.legacy_floor {
            amounts(floor.day, &floor.usdc, &floor.eth, today)?;
            if floor.day < today {
                file.legacy_floor = None;
            }
        }
        return Ok(file);
    }

    let old: OwnerSpend = serde_json::from_str(raw).map_err(|_| invalid())?;
    let (usdc, eth) = amounts(old.day, &old.usdc, &old.eth, today)?;
    // 소유자를 알 수 없는 사용액은 당일에만 모든 지갑의 한도에서 차감한다.
    let legacy_floor =
        (old.day == today && (!usdc.is_zero() || !eth.is_zero())).then(|| LegacyFloor {
            day: today,
            usdc: usdc.to_string(),
            eth: eth.to_string(),
        });
    Ok(SpendFileV2 {
        v: 2,
        by_owner: BTreeMap::new(),
        legacy_floor,
    })
}

pub(crate) fn effective_today_totals(
    file: &SpendFileV2,
    owner: &WalletOwner,
    today: u64,
) -> Result<(U256, U256), String> {
    if file.by_owner.values().any(|entry| entry.day > today) {
        return Err(invalid());
    }
    let (mut usdc, mut eth) = (U256::ZERO, U256::ZERO);
    if let Some(entry) = file.by_owner.get(owner.as_str()).filter(|s| s.day == today) {
        usdc = decimal(&entry.usdc)?;
        eth = decimal(&entry.eth)?;
    }
    if let Some(floor) = &file.legacy_floor {
        let (u, e) = amounts(floor.day, &floor.usdc, &floor.eth, today)?;
        if floor.day == today {
            usdc = usdc.checked_add(u).ok_or_else(invalid)?;
            eth = eth.checked_add(e).ok_or_else(invalid)?;
        }
    }
    Ok((usdc, eth))
}

fn balance(entry: &mut OwnerSpend, is_usdc: bool) -> &mut String {
    if is_usdc {
        &mut entry.usdc
    } else {
        &mut entry.eth
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply_reserve(
    file: &mut SpendFileV2,
    owner: &WalletOwner,
    today: u64,
    is_usdc: bool,
    amount: U256,
) -> Result<(), String> {
    let (usdc, eth) = effective_today_totals(file, owner, today)?;
    let total = if is_usdc { usdc } else { eth };
    total.checked_add(amount).ok_or_else(invalid)?;

    let fresh = || OwnerSpend {
        day: today,
        usdc: "0".into(),
        eth: "0".into(),
        refunded: Vec::new(),
    };
    let entry = file.by_owner.entry(owner.to_string()).or_insert_with(fresh);
    if entry.day < today {
        *entry = fresh();
    }
    let value = balance(entry, is_usdc);
    *value = decimal(value)?
        .checked_add(amount)
        .ok_or_else(invalid)?
        .to_string();
    if file.legacy_floor.as_ref().is_some_and(|f| f.day < today) {
        file.legacy_floor = None;
    }
    Ok(())
}

fn refund(entry: &mut OwnerSpend, is_usdc: bool, amount: U256) -> Result<bool, String> {
    let value = balance(entry, is_usdc);
    let before = decimal(value)?;
    let after = before.saturating_sub(amount);
    if before == after {
        return Ok(false);
    }
    *value = after.to_string();
    Ok(true)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply_refund(
    file: &mut SpendFileV2,
    owner: &WalletOwner,
    day: u64,
    is_usdc: bool,
    amount: U256,
) -> Result<bool, String> {
    let Some(entry) = file
        .by_owner
        .get_mut(owner.as_str())
        .filter(|s| s.day == day)
    else {
        return Ok(false);
    };
    refund(entry, is_usdc, amount)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply_refund_once(
    file: &mut SpendFileV2,
    owner: &WalletOwner,
    day: u64,
    refund_key: &str,
    is_usdc: bool,
    amount: U256,
) -> Result<bool, String> {
    let Some(entry) = file
        .by_owner
        .get_mut(owner.as_str())
        .filter(|s| s.day == day)
    else {
        return Ok(false);
    };
    if refund_key.is_empty() || entry.refunded.iter().any(|k| k == refund_key) {
        return Ok(false);
    }
    refund(entry, is_usdc, amount)?;
    entry.refunded.push(refund_key.into());
    Ok(true)
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
