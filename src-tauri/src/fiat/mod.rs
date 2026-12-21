// 보조 통화 표시 — 홈 잔액 옆 «≈ 금액» 용 시세 한 가지만 받아 온다.
// 결제·한도·서명은 이 값을 읽지 않는다. 표시 전용이라 실패하면 조용히 숨긴다.

#[cfg(test)]
mod tests;

use crate::chain::active_chain;
use crate::settings::read_settings;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// 시세 요청 주소. 주소·잔액·고른 통화를 싣지 않도록 누구에게나 같은 고정 URL 하나만 쓴다.
pub(crate) const PRICE_URL: &str = "https://api.coinbase.com/v2/exchange-rates?currency=USDC";

/// 고를 수 있는 보조 통화(ISO 4217).
pub(crate) const FIATS: [&str; 5] = ["USD", "EUR", "JPY", "KRW", "GBP"];

/// 성공한 시세를 다시 쓰는 시간. 대략 보기용이라 길게 둬 요청 횟수를 줄인다.
const FRESH_FOR: Duration = Duration::from_secs(10 * 60);
/// 실패 뒤 다시 묻기까지 기다리는 시간(창 여러 개가 연달아 묻는 것을 막는다).
const RETRY_AFTER: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(8);
/// 응답 본문 상한. 정상 응답은 수십 KB 안쪽이다.
const MAX_BODY: usize = 256 * 1024;

/// 저장값을 지원 통화 코드로 정규화한다. 모르는 값은 끄기로 본다.
pub(crate) fn normalize(code: Option<&str>) -> Option<&'static str> {
    let code = code?.trim();
    FIATS.iter().copied().find(|f| f.eq_ignore_ascii_case(code))
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct FiatRate {
    pub currency: &'static str,
    /// 1 USDC 당 보조 통화 금액.
    pub rate: f64,
}

#[derive(Default)]
struct Cache {
    rates: Option<(Instant, BTreeMap<String, f64>)>,
    failed_at: Option<Instant>,
}

static CACHE: Mutex<Cache> = Mutex::const_new(Cache {
    rates: None,
    failed_at: None,
});

/// 응답 JSON 에서 양의 유한 시세만 골라 낸다.
pub(crate) fn parse_rates(body: &[u8]) -> Option<BTreeMap<String, f64>> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let data = v.get("data")?;
    if data.get("currency")?.as_str()? != "USDC" {
        return None;
    }
    let rates = data
        .get("rates")?
        .as_object()?
        .iter()
        .filter(|(k, _)| FIATS.contains(&k.as_str()))
        .filter_map(|(k, v)| {
            let n: f64 = v.as_str()?.parse().ok()?;
            (n.is_finite() && n > 0.0).then(|| (k.clone(), n))
        })
        .collect::<BTreeMap<_, _>>();
    (!rates.is_empty()).then_some(rates)
}

async fn fetch() -> Option<BTreeMap<String, f64>> {
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Kura")
        .build()
        .ok()?;
    let mut resp = client.get(PRICE_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_BODY {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    parse_rates(&body)
}

/// 보조 통화가 꺼져 있거나 테스트넷이면 요청 없이 `None`.
#[tauri::command]
pub(crate) async fn fiat_rate() -> Option<FiatRate> {
    let currency = normalize(read_settings().fiat.as_deref())?;
    if active_chain().testnet {
        return None;
    }
    // 잠금을 요청 동안 쥐어 여러 창이 동시에 물어도 요청은 한 번만 나간다.
    let mut cache = CACHE.lock().await;
    let fresh = cache
        .rates
        .as_ref()
        .filter(|(at, _)| at.elapsed() < FRESH_FOR)
        .map(|(_, r)| r.clone());
    let rates = match fresh {
        Some(r) => r,
        None if cache.failed_at.is_some_and(|at| at.elapsed() < RETRY_AFTER) => return None,
        None => match fetch().await {
            Some(r) => {
                cache.rates = Some((Instant::now(), r.clone()));
                cache.failed_at = None;
                r
            }
            None => {
                cache.failed_at = Some(Instant::now());
                return None;
            }
        },
    };
    rates.get(currency).map(|&rate| FiatRate { currency, rate })
}
