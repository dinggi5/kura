// `Cache-Control`·`Age`에서 보관 가능한 초를 읽는다. 신선도는 데이터를 아는 판매자가 정한다.

use kura_shared::CACHE_MAX_TTL_SECS;
use reqwest::header::{HeaderMap, AGE, CACHE_CONTROL};

/// 보관 금지(`no-store`·`no-cache` 계열)이거나 `max-age`가 없거나 비정상이면 None.
/// `private`는 한 사람의 지갑 캐시이므로 허용한다. `max-age`가 여러 번이면 짧은 쪽을 쓴다.
pub fn ttl_from_cache_control(v: &str) -> Option<u64> {
    let mut max_age: Option<u64> = None;
    for part in v.split(',').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if lower == "no-store" || lower.starts_with("no-cache") {
            return None;
        }
        let Some((name, value)) = lower.split_once('=') else {
            continue;
        };
        if name.trim() != "max-age" {
            continue;
        }
        let n = value.trim().trim_matches('"').parse::<u64>().ok()?;
        max_age = Some(max_age.map_or(n, |m| m.min(n)));
    }
    max_age.filter(|&n| n > 0)
}

/// 여러 줄의 `Cache-Control`을 합쳐 읽고 이미 묵은 시간(`Age`)을 뺀 뒤 상한을 적용한다.
pub fn ttl_from_headers(h: &HeaderMap) -> Option<u64> {
    let mut lines = Vec::new();
    for v in h.get_all(CACHE_CONTROL) {
        lines.push(v.to_str().ok()?);
    }
    if lines.is_empty() {
        return None;
    }
    let ttl = ttl_from_cache_control(&lines.join(","))?;
    let age = match h.get(AGE) {
        None => 0,
        Some(v) => v.to_str().ok()?.trim().parse::<u64>().ok()?,
    };
    ttl.checked_sub(age)
        .filter(|&n| n > 0)
        .map(|n| n.min(CACHE_MAX_TTL_SECS))
}
