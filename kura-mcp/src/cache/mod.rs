// x402 유료 응답 캐시와 판매자별 빈도 한도.
// 판매자가 `Cache-Control: max-age`로 허락한 동안만, 같은 체인·소유자·계정·에이전트·URL에 한해 다시 돌려준다.
// 캐시는 돈이 나간 기록이 아니므로 한도·내역·정산에는 영향이 없고, 저장 실패도 결제 결과를 바꾸지 않는다.

mod paid;
mod rate;
mod saving;
mod store;
#[cfg(test)]
mod tests;
mod ttl;

use crate::fetch::FetchRequest;
use kura_shared::normalize_evm_address;
use reqwest::header::HeaderMap;
use std::sync::Mutex;

pub use paid::{keep_paid, keep_paid_in, serve, PaidFacts};
pub use rate::{seller_check, seller_check_in};
pub use saving::{append_saving_in, display_url};
pub use store::{evict_in, lookup_in, store_in, CachedResponse, CACHE_VERSION};
pub use ttl::{ttl_from_cache_control, ttl_from_headers};

/// URL 길이 상한. 키와 기록 파일이 과도하게 커지지 않게 한다.
const MAX_URL_CHARS: usize = 4096;
/// 모델에 다시 전달할 헤더 한 줄의 상한.
const MAX_HEADER_BYTES: usize = 16 * 1024;
/// 같은 프로세스에서 아직 회수되지 않은 결제 응답 메타의 상한.
const PENDING_CAP: usize = 16;

/// 캐시 칸을 가르는 값. 이 중 하나라도 다르면 다른 칸이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub chain_id: u64,
    /// 계정 0 소문자 주소.
    pub owner: String,
    /// 활성 계정 소문자 주소.
    pub from: String,
    /// 에이전트 키 주소, 키가 없으면 `keyless:<id>`(id가 없으면 빈 칸).
    pub agent: String,
    /// 절약 기록에 남길 에이전트 id(키 칸에는 들어가지 않는다).
    pub agent_id: String,
    /// 정규화한 요청 URL(조각 제거).
    pub url: String,
}

impl Scope {
    /// 지금 사이드카가 이 요청으로 쓸 캐시 칸. `KURA_AGENT` 오타·손상 키는 Err로 즉시 막는다.
    /// 평문 GET이 아니거나 지갑을 확정하지 못하면 Ok(None).
    pub fn current(url: &str, request: &FetchRequest) -> Result<Option<Scope>, String> {
        Self::current_for(url, request, None)
    }

    /// `agent_override`(워커 등)가 있으면 그 id의 키로 칸을 정하고, 키가 없거나 손상이면 Err다.
    pub fn current_for(
        url: &str,
        request: &FetchRequest,
        agent_override: Option<&str>,
    ) -> Result<Option<Scope>, String> {
        let (agent, agent_id) = crate::agent::slot_for(agent_override)?.cache_pair();
        if !request.is_plain_get() {
            return Ok(None);
        }
        let Some(url) = cache_url(url) else {
            return Ok(None);
        };
        let Ok(status) = crate::wallet::wallet_status() else {
            return Ok(None);
        };
        if status.state != "encrypted" {
            return Ok(None);
        }
        let find = |index: u32| {
            status
                .accounts
                .iter()
                .find(|a| a.index == index)
                .and_then(|a| normalize_evm_address(&a.address).ok())
        };
        let (Some(owner), Some(from)) = (find(0), find(status.account)) else {
            return Ok(None);
        };
        Ok(Some(Scope {
            chain_id: crate::chain::active_chain().chain_id,
            owner,
            from,
            agent,
            agent_id,
            url,
        }))
    }
}

/// 캐시 키로 쓸 URL. 인증정보가 든 URL은 디스크에 남기지 않도록 캐시하지 않는다.
pub fn cache_url(raw: &str) -> Option<String> {
    let mut u = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https")
        || !u.username().is_empty()
        || u.password().is_some()
        || u.host_str().is_none()
    {
        return None;
    }
    u.set_fragment(None);
    let s = u.to_string();
    (s.len() <= MAX_URL_CHARS).then_some(s)
}

/// 결제 재요청 응답에서 캐시에 필요한 메타(보관 기간과 다시 검사할 헤더).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaidResponse {
    /// 보관 가능한 초. 판매자가 허락하지 않았거나 다시 검사할 수 없는 헤더가 있으면 None.
    pub ttl: Option<u64>,
    pub headers: Vec<(String, String)>,
}

impl PaidResponse {
    pub fn from_headers(h: &HeaderMap) -> Self {
        let mut ttl = ttl_from_headers(h);
        // 압축된 본문은 원문 그대로 다시 검사할 수 없으므로 보관하지 않는다.
        if h.contains_key(reqwest::header::CONTENT_ENCODING) {
            ttl = None;
        }
        let mut headers = Vec::new();
        for name in [
            "content-type",
            "payment-response",
            "x-payment-response",
            "payment-required",
        ] {
            for v in h.get_all(name) {
                match v.to_str() {
                    Ok(s) if s.len() <= MAX_HEADER_BYTES => headers.push((name.into(), s.into())),
                    _ => ttl = None,
                }
            }
        }
        Self { ttl, headers }
    }

    /// 출처 재검사에 쓸 헤더 맵.
    pub fn header_map(headers: &[(String, String)]) -> Option<HeaderMap> {
        let mut map = HeaderMap::new();
        for (k, v) in headers {
            let name = reqwest::header::HeaderName::from_bytes(k.as_bytes()).ok()?;
            let value = reqwest::header::HeaderValue::from_str(v).ok()?;
            map.append(name, value);
        }
        Some(map)
    }
}

static PENDING: Mutex<Vec<(String, PaidResponse)>> = Mutex::new(Vec::new());

/// 결제 재요청 응답 헤더를 인가 nonce로 잠시 맡겨 둔다(본문을 읽기 전에 호출한다).
pub fn note_paid_response(nonce: Option<&str>, headers: &HeaderMap) {
    let Some(nonce) = nonce.filter(|n| !n.is_empty()) else {
        return;
    };
    let item = PaidResponse::from_headers(headers);
    let mut g = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    g.retain(|(n, _)| n != nonce);
    if g.len() >= PENDING_CAP {
        g.remove(0);
    }
    g.push((nonce.to_string(), item));
}

/// 맡겨 둔 응답 메타를 꺼낸다(한 번만).
pub fn take_paid_response(nonce: &str) -> Option<PaidResponse> {
    let mut g = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    let i = g.iter().position(|(n, _)| n == nonce)?;
    Some(g.remove(i).1)
}
