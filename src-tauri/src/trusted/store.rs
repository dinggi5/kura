use crate::i18n::ts;
use crate::policy::{
    owner::deserialize_by_owner, TrustedSeller, WalletOwner, MAX_TRUSTED_SELLERS,
};
#[cfg(test)]
use crate::store::DurableError;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrustedFileV2 {
    pub(crate) v: u8,
    #[serde(deserialize_with = "deserialize_by_owner")]
    pub(crate) by_owner: BTreeMap<String, Vec<String>>,
    /// 소유자별 x402 허용 판매자 쌍. 비어 있으면 생략해 기존 파일과 같은 바이트를 쓴다.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_sellers_by_owner"
    )]
    pub(crate) sellers_by_owner: BTreeMap<String, Vec<TrustedSeller>>,
}

impl Default for TrustedFileV2 {
    fn default() -> Self {
        Self {
            v: 2,
            by_owner: BTreeMap::new(),
            sellers_by_owner: BTreeMap::new(),
        }
    }
}

/// 허용 판매자 쌍을 정규화·정렬·중복 제거하고 상한을 확인한다.
pub(crate) fn normalize_sellers(list: &[TrustedSeller]) -> Result<Vec<TrustedSeller>, String> {
    let mut out = list
        .iter()
        .map(|s| TrustedSeller::normalize(&s.origin, &s.pay_to))
        .collect::<Result<Vec<_>, _>>()?;
    out.sort_unstable();
    out.dedup();
    if out.len() > MAX_TRUSTED_SELLERS {
        return Err(ts!(
            "허용 판매자가 너무 많습니다.",
            "There are too many allowed sellers."
        )
        .into());
    }
    Ok(out)
}

fn deserialize_sellers_by_owner<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Vec<TrustedSeller>>, D::Error> {
    let raw: BTreeMap<String, Vec<TrustedSeller>> = deserialize_by_owner(d)?;
    raw.into_iter()
        .filter(|(_, list)| !list.is_empty())
        .map(|(owner, list)| {
            normalize_sellers(&list)
                .map(|list| (owner, list))
                .map_err(serde::de::Error::custom)
        })
        .collect()
}

pub(crate) fn sellers_for(file: &TrustedFileV2, owner: &WalletOwner) -> Vec<TrustedSeller> {
    file.sellers_by_owner
        .get(owner.as_str())
        .cloned()
        .unwrap_or_default()
}

fn normalize(addr: &str) -> String {
    addr.trim().to_lowercase()
}

pub(super) fn is_legacy(raw: &str) -> bool {
    raw.trim_start().starts_with('[')
}

#[cfg(test)]
pub(super) fn backup_legacy(path: &std::path::Path, raw: &str) {
    let backup = path.with_extension("legacy.json");
    // 최초 원본만 보존하고 백업 실패가 새 승인 저장을 막지 않게 한다.
    if backup.exists() {
        return;
    }
    match crate::store::create_durable(&backup, raw.as_bytes()) {
        Ok(()) | Err(DurableError::NotDurable(_)) => {}
        Err(DurableError::NotWritten(_)) => return,
    }
    if let Ok(meta) = std::fs::metadata(&backup) {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = std::fs::set_permissions(backup, permissions);
    }
}

pub(crate) fn parse_trusted_file(raw: &str) -> Result<TrustedFileV2, String> {
    // 구버전 목록은 승인한 지갑을 알 수 없어 어느 지갑에도 승계하지 않는다.
    if is_legacy(raw) {
        serde_json::from_str::<Vec<serde_json::Value>>(raw).map_err(|e| e.to_string())?;
        return Ok(TrustedFileV2::default());
    }
    let mut file: TrustedFileV2 = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if file.v != 2 {
        return Err(ts!(
            "지원하지 않는 신뢰 주소 파일 버전입니다.",
            "Unsupported trusted-address file version."
        )
        .into());
    }
    for list in file.by_owner.values_mut() {
        for addr in list.iter_mut() {
            *addr = normalize(addr);
        }
        list.retain(|addr| !addr.is_empty());
        list.sort_unstable();
        list.dedup();
    }
    Ok(file)
}

pub(crate) fn addrs_for(file: &TrustedFileV2, owner: &WalletOwner) -> Vec<String> {
    file.by_owner
        .get(owner.as_str())
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn is_trusted_for(file: &TrustedFileV2, owner: &WalletOwner, addr: &str) -> bool {
    file.by_owner
        .get(owner.as_str())
        .is_some_and(|list| list.binary_search(&normalize(addr)).is_ok())
}

#[cfg(test)]
pub(crate) fn insert_for(file: &mut TrustedFileV2, owner: &WalletOwner, addr: &str) -> bool {
    let addr = normalize(addr);
    if addr.is_empty() {
        return false;
    }
    let list = file.by_owner.entry(owner.to_string()).or_default();
    let Err(pos) = list.binary_search(&addr) else {
        return false;
    };
    list.insert(pos, addr);
    true
}

#[cfg(test)]
pub(crate) fn remove_for(file: &mut TrustedFileV2, owner: &WalletOwner, addr: &str) -> bool {
    let Some(list) = file.by_owner.get_mut(owner.as_str()) else {
        return false;
    };
    let Ok(pos) = list.binary_search(&normalize(addr)) else {
        return false;
    };
    list.remove(pos);
    true
}
