// x402_fetch 요청 조립과 응답 처리.
//
// - 요청: `FetchRequest` 하나로 첫 요청과 결제 재요청을 조립해 승인한 요청과 동일한 method·headers·body를 보장한다.
// - 응답: 텍스트·JSON은 본문으로 반환하고(길이 상한 초과 시 전체를 파일 저장), 바이너리는 파일로 저장한다.

mod request;
mod response;
mod storage;
#[cfg(test)]
mod tests;

pub use request::{FetchRequest, MAX_REQUEST_BODY_BYTES};
pub use response::{
    classify, read_limited, read_response, FetchedBody, InlineImage, MAX_BODY_CHARS,
    MAX_INLINE_IMAGE_BYTES, MAX_RESPONSE_BYTES,
};
pub(crate) use response::{read_limited_for, read_response_for};
pub use storage::mime_of;

pub(crate) fn redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// 원본 본문과 모델에 전달할 헤더를 함께 검사해 항목별 상한을 적용한다.
pub(crate) fn record_received(
    owner: Option<&str>,
    url: &reqwest::Url,
    headers: &reqwest::header::HeaderMap,
    bytes: &[u8],
    incomplete: bool,
) -> Result<(), String> {
    use crate::taint;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use reqwest::header::CONTENT_TYPE;

    let declared = headers.get(CONTENT_TYPE).map(|v| v.to_str().ok());
    let content_type = declared.flatten().unwrap_or_default();
    let mime = mime_of(content_type);
    let prefix = &bytes[..bytes.len().min(kura_shared::TAINT_MAX_SCAN_BYTES)];
    let mut partial = incomplete
        || declared.is_some_and(|v| v.is_none())
        || storage::foreign_charset(content_type)
        || !storage::textual_bytes(&mime, prefix)
        || prefix.contains(&0)
        || headers.contains_key(reqwest::header::CONTENT_ENCODING);
    let mut extras = Vec::new();
    for name in ["payment-required", "payment-response", "x-payment-response"] {
        for header in headers.get_all(name) {
            match header.to_str().ok().and_then(|s| B64.decode(s.trim()).ok()) {
                Some(decoded) => extras.push(decoded),
                None => {
                    partial = true;
                    extras.push(header.as_bytes().to_vec());
                }
            }
        }
    }
    let mut redirect = None;
    if let Some(value) = headers.get(reqwest::header::LOCATION) {
        if let Some(next) = value.to_str().ok().and_then(|l| url.join(l).ok()) {
            if matches!(next.scheme(), "http" | "https") {
                // 이동 대상 origin은 별도 리다이렉트 항목에 한 번만 남긴다.
                for part in [Some(next.path()), next.query(), next.fragment()]
                    .into_iter()
                    .flatten()
                {
                    extras.push(part.as_bytes().to_vec());
                }
                redirect = Some(next);
            } else {
                partial = true;
            }
        } else {
            partial = true;
        }
        if redirect.is_none() {
            extras.push(value.as_bytes().to_vec());
        }
    }
    let mut parts = vec![bytes, mime.as_bytes()];
    parts.extend(extras.iter().map(Vec::as_slice));
    taint::record_response(owner, url, &parts, partial)?;
    if let Some(next) = redirect {
        taint::record_redirect_hops(owner, &[url.clone(), next])?;
    }
    Ok(())
}
