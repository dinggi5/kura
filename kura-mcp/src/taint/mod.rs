// 모델에 노출할 외부 응답의 출처만 기록한다. 본문과 요청 URL은 보관하지 않는다.
mod extract;
mod store;
#[cfg(test)]
mod tests;

use crate::{payment::now_secs, ts, wallet};
use extract::{entry, origin, scan};
use kura_shared::{
    normalize_evm_address, ResponseTaint, TaintEvidence, TAINT_MAX_STR_CHARS,
    TAINT_UNATTRIBUTED_KEY,
};
use reqwest::Url;

pub(crate) fn current_owner() -> Option<String> {
    let wallet = wallet::wallet_status().ok()?;
    wallet
        .accounts
        .into_iter()
        .find(|a| a.index == 0)
        .map(|a| a.address)
        .or_else(|| wallet.address.filter(|_| wallet.account == 0))
}

pub(crate) fn unavailable() -> String {
    ts!(
        "외부 응답의 출처를 기록하지 못해 내용을 표시하지 않았어요.",
        "The external response was withheld because its source could not be recorded."
    )
    .into()
}

fn save(owner: Option<&str>, entries: Vec<ResponseTaint>) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let dir = wallet::jigap_dir().map_err(|_| unavailable())?;
    store::update(&dir, &store::key(owner), entries, now_secs())
        .map(|_| ())
        .map_err(|_| unavailable())
}

fn source(url: &Url) -> Result<String, String> {
    origin(url)
        .filter(|s| s.len() <= TAINT_MAX_STR_CHARS)
        .ok_or_else(unavailable)
}

pub(crate) fn record_response(
    owner: Option<&str>,
    url: &Url,
    parts: &[&[u8]],
    partial: bool,
) -> Result<(), String> {
    let mut item = entry(source(url)?, now_secs());
    item.partial = partial;
    for part in parts {
        scan(&mut item, part);
    }
    if !item.partial && item.addresses.is_empty() && item.cross_origins.is_empty() {
        return Ok(());
    }
    save(owner, vec![item])
}

pub(crate) fn record_partial(owner: Option<&str>, url: &Url) -> Result<(), String> {
    record_response(owner, url, &[], true)
}

pub(crate) fn record_redirect_hops(owner: Option<&str>, hops: &[Url]) -> Result<(), String> {
    let mut entries = Vec::new();
    for pair in hops.windows(2) {
        let mut item = entry(source(&pair[0])?, now_secs());
        let next = source(&pair[1])?;
        if next != item.source_origin {
            item.from_redirect = true;
            item.cross_origins.push(next);
            entries.push(item);
        }
    }
    save(owner, entries)
}

// RPC 오류와 레지스트리 메타데이터에도 서버가 제어하는 문자열이 포함될 수 있다.
pub fn track_rpc<T: serde::Serialize>(rpc: &str, result: Result<T, String>) -> Result<T, String> {
    let url = Url::parse(rpc).map_err(|_| unavailable())?;
    let bytes = match &result {
        Ok(v) => serde_json::to_vec(v).map_err(|_| unavailable())?,
        Err(e) => e.as_bytes().to_vec(),
    };
    record_response(current_owner().as_deref(), &url, &[&bytes], false)?;
    result
}

pub(crate) fn evaluate_payment_taint(owner: Option<&str>, hops: &[Url], to: &str) -> TaintEvidence {
    let Ok(dir) = wallet::jigap_dir() else {
        return TaintEvidence::tainted("partial:store");
    };
    let key = store::key(owner);
    let mut entries = Vec::new();
    let mut degraded = false;
    let now = now_secs();
    for k in std::iter::once(key.as_str())
        .chain((key != TAINT_UNATTRIBUTED_KEY).then_some(TAINT_UNATTRIBUTED_KEY))
    {
        match store::update(&dir, k, Vec::new(), now) {
            Ok(file) => {
                entries.extend(file.entries);
                degraded |= file.store_degraded_at.is_some();
            }
            Err(_) => degraded = true,
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.at_secs));
    decide(&entries, degraded, hops, to)
}

fn evidence(s: String) -> TaintEvidence {
    if TaintEvidence::is_valid_tainted_from(&s) {
        TaintEvidence::tainted(s)
    } else {
        TaintEvidence::tainted("partial:store")
    }
}

fn decide(entries: &[ResponseTaint], degraded: bool, hops: &[Url], to: &str) -> TaintEvidence {
    let Some(origins) = hops.iter().map(origin).collect::<Option<Vec<_>>>() else {
        return TaintEvidence::tainted("partial:store");
    };
    if let Some(pair) = origins.windows(2).rev().find(|p| p[0] != p[1]) {
        return evidence(format!("redirect:{}", pair[0]));
    }
    let external = || {
        entries
            .iter()
            .filter(|e| Some(&e.source_origin) != origins.last())
    };
    for item in external() {
        if [origins.first(), origins.last()]
            .into_iter()
            .flatten()
            .any(|s| item.cross_origins.contains(s))
        {
            return evidence(if item.from_redirect {
                format!("redirect:{}", item.source_origin)
            } else {
                item.source_origin.clone()
            });
        }
    }
    if let Ok(address) = normalize_evm_address(to) {
        if let Some(item) = external().find(|e| e.addresses.contains(&address)) {
            return evidence(item.source_origin.clone());
        }
    }
    if let Some(item) = external().find(|e| e.partial) {
        return evidence(format!("partial:{}", item.source_origin));
    }
    if degraded {
        return TaintEvidence::tainted("partial:store");
    }
    TaintEvidence::clean()
}
