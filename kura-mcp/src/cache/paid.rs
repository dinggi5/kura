// x402 흐름과 캐시를 잇는다. 적중 응답도 모델에 닿기 전에 출처 추적을 다시 기록한다.

use super::rate::seller_origin;
use super::store::{lookup_in, sha256_hex, store_in, CachedResponse, CACHE_VERSION};
use super::{display_url, PaidResponse, Scope};
use crate::fetch::FetchedBody;
use crate::flow::X402Outcome;
use crate::x402::SettlementEvidence;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use kura_shared::{
    savings_file_name, SavingEntry, CACHE_DIR, CACHE_ENTRY_MAX_BYTES, SAVINGS_KEEP_SECS,
    SAVINGS_MAX_BYTES,
};
use reqwest::Url;
use std::path::Path;

/// 캐시에 있으면 출처 기록 → 절약 기록 순으로 처리해 돌려준다.
/// 출처를 기록하지 못하면 응답을 주지 않는다(fail-closed).
pub fn serve(
    scope: &Scope,
    owner: Option<&str>,
    project: &str,
) -> Result<Option<X402Outcome>, String> {
    let Ok(dir) = crate::wallet::jigap_dir() else {
        return Ok(None);
    };
    let now = crate::payment::now_secs();
    let Some((rec, body)) = lookup_in(&dir.join(CACHE_DIR), scope, now) else {
        return Ok(None);
    };
    let url = Url::parse(&rec.url).map_err(|_| crate::taint::unavailable())?;
    let headers = PaidResponse::header_map(&rec.headers).ok_or_else(crate::taint::unavailable)?;
    crate::fetch::record_received(owner, &url, &headers, &body, false)
        .map_err(|_| crate::taint::unavailable())?;
    let saving = SavingEntry {
        ts: now,
        owner: rec.owner.clone(),
        from: rec.from.clone(),
        url: display_url(&rec.url),
        origin: rec.origin.clone(),
        amount: rec.amount.clone(),
        pay_to: rec.pay_to.clone(),
        project: project.to_string(),
        agent: scope.agent_id.clone(),
    };
    let path = dir.join(savings_file_name(rec.chain_id));
    if let Err(e) = super::append_saving_in(&path, &saving, SAVINGS_MAX_BYTES, SAVINGS_KEEP_SECS) {
        eprintln!("[kura] 절약 기록 실패: {e}");
    }
    let text = String::from_utf8(body).map_err(|_| crate::taint::unavailable())?;
    Ok(Some(X402Outcome::Cached {
        saved: rec.amount,
        pay_to: rec.pay_to,
        resource: rec.url,
        http_status: rec.status,
        cached_at: rec.stored_at,
        expires_at: rec.expires_at,
        body: FetchedBody {
            bytes: text.len(),
            text,
            content_type: rec.content_type,
            ..FetchedBody::default()
        },
    }))
}

/// 결제가 끝난 뒤 캐시 저장 판단에 필요한 사실.
pub struct PaidFacts<'a> {
    pub scope: &'a Scope,
    /// 402를 돌려준 최종 URL.
    pub final_url: &'a Url,
    /// 첫 요청이 리다이렉트를 거쳤는지 여부.
    pub redirected: bool,
    /// 요청에 각인된 체인.
    pub chain_id: u64,
    /// 요청에 각인된 결제 계정과 소유자.
    pub from: &'a str,
    pub root_owner: Option<&'a str>,
    pub response: Option<PaidResponse>,
}

fn same_addr(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// 정산 확인·본문 완전·글자 본문·리다이렉트 없음·같은 계정일 때만 기록을 만든다.
fn candidate(f: &PaidFacts<'_>, out: &X402Outcome, now: u64) -> Option<CachedResponse> {
    let X402Outcome::Paid {
        notice,
        http_status,
        evidence: SettlementEvidence::Verified { .. },
        amount,
        pay_to,
        settlement,
        body,
        ..
    } = out
    else {
        return None;
    };
    let s = f.scope;
    let resp = f.response.as_ref()?;
    let ttl = resp.ttl?;
    let complete = notice.is_empty()
        && !settlement.is_empty()
        && (200..300).contains(http_status)
        && !body.incomplete
        && !body.save_failed
        && body.saved_file.is_empty()
        && body.saving_file.is_empty()
        && body.image.is_none()
        // 본문 글자가 받은 바이트 그대로일 때만 보관한다.
        && body.bytes == body.text.len()
        && body.bytes <= CACHE_ENTRY_MAX_BYTES;
    let same = !f.redirected
        && super::cache_url(f.final_url.as_str()).as_deref() == Some(s.url.as_str())
        && f.chain_id == s.chain_id
        && same_addr(f.from, &s.from)
        && f.root_owner.is_some_and(|o| same_addr(o, &s.owner));
    if !complete || !same {
        return None;
    }
    let bytes = body.text.as_bytes();
    Some(CachedResponse {
        v: CACHE_VERSION,
        chain_id: s.chain_id,
        owner: s.owner.clone(),
        from: s.from.clone(),
        agent: s.agent.clone(),
        url: s.url.clone(),
        stored_at: now,
        expires_at: now.saturating_add(ttl.min(kura_shared::CACHE_MAX_TTL_SECS)),
        status: *http_status,
        content_type: body.content_type.clone(),
        headers: resp.headers.clone(),
        body_b64: B64.encode(bytes),
        sha256: sha256_hex(bytes),
        bytes: bytes.len() as u64,
        amount: amount.clone(),
        pay_to: pay_to.clone(),
        origin: seller_origin(f.final_url)?,
    })
}

/// 조건을 만족하면 `dir`(지갑 폴더)에 저장하고 저장 여부를 돌려준다.
pub fn keep_paid_in(dir: &Path, f: &PaidFacts<'_>, out: &X402Outcome, now: u64) -> bool {
    let Some(rec) = candidate(f, out, now) else {
        return false;
    };
    match store_in(&dir.join(CACHE_DIR), &rec, now) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[kura] 응답 캐시 저장 실패: {e}");
            false
        }
    }
}

/// 저장 실패는 결제 결과에 영향을 주지 않는다.
pub fn keep_paid(f: &PaidFacts<'_>, out: &X402Outcome) {
    if let Ok(dir) = crate::wallet::jigap_dir() {
        keep_paid_in(&dir, f, out, crate::payment::now_secs());
    }
}
