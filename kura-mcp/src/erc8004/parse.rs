// ERC-8004 등록 URI(`data:`) 파싱과 주소·도메인 대조 로직.
// 외부 웹 요청 없이 온체인 문자열만 정규화·비교한다.

use base64::{
    engine::general_purpose::{STANDARD as B64, STANDARD_NO_PAD as B64_NP},
    Engine,
};

use super::{AgentRecord, AgentTrust};

/// 외부 온체인 입력(tokenURI·등록 JSON)의 바이트 상한.
const MAX_URI_BYTES: usize = 64 * 1024;

/// 표시용 `declared_name` 문자 수 상한(MCP 결과 전용).
pub(super) const MAX_NAME_CHARS: usize = 120;

/// 대조할 서비스 호스트 개수 상한.
const MAX_SERVICE_DOMAINS: usize = 16;

/// URL에서 호스트를 추출한다(소문자 정규화, userinfo·포트·선행 `www.` 제거). 스킴이 없으면 None.
pub fn host_of(url: &str) -> Option<String> {
    let s = url.trim();
    let (_, rest) = s.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // authority에 공백이 포함되면 깨진 URL이므로 정규화하지 않고 거부한다.
    if authority.chars().any(char::is_whitespace) {
        return None;
    }
    // userinfo@host 형태에서 마지막 `@` 뒤를 취한다.
    let hostport = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    // IPv6 리터럴은 대괄호까지 유지하고, 그 외는 포트(`:`) 앞을 취한다.
    let host = match hostport.find(']') {
        Some(close) => &hostport[..=close],
        None => hostport.split(':').next().unwrap_or(hostport),
    };
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':'))
    {
        return None;
    }
    let host = match host.strip_prefix("www.") {
        Some(h) => h.to_string(),
        None => host,
    };
    (!host.is_empty()).then_some(host)
}

/// RFC 2397 `data:` URI용 퍼센트 디코딩(UTF-8 검증은 호출자 책임).
/// form 인코딩이 아니므로 `+`는 유지하고, 깨진 `%` 시퀀스는 임의 치환 없이 원문을 남겨 JSON 파싱에서 거른다.
fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// `data:` URI 본문을 문자열로 디코딩한다(웹 요청 없음).
fn decode_data_uri(uri: &str) -> Option<String> {
    let (meta, payload) = uri.split_once(',')?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        // 비-base64 `data:` URI 본문은 RFC 2397 퍼센트 인코딩이다.
        return String::from_utf8(percent_decode(payload)).ok();
    }
    let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = B64
        .decode(&cleaned)
        .ok()
        .or_else(|| B64_NP.decode(&cleaned).ok())?;
    if bytes.len() > MAX_URI_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// 등록 JSON의 `services[]`에서 http(s) 호스트를 추출한다(`name == "web"` 우선, 중복 제거, 상한 적용).
fn service_domains_from_registration(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(services) = v.get("services").and_then(|s| s.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut push = |h: String| {
        if out.len() < MAX_SERVICE_DOMAINS && !out.contains(&h) {
            out.push(h);
        }
    };
    for web_only in [true, false] {
        for s in services {
            let name = s.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if web_only != name.eq_ignore_ascii_case("web") {
                continue;
            }
            let ep = s.get("endpoint").and_then(|e| e.as_str()).unwrap_or("");
            let low = ep.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") {
                if let Some(h) = host_of(ep) {
                    push(h);
                }
            }
        }
    }
    out
}

/// `tokenURI`에서 기재 서비스 도메인 목록을 추출한다.
/// `data:` URI만 파싱하며 `http(s)`·`ipfs:` 등은 웹 요청 없이 빈 목록을 반환한다
/// (`http(s)` 호스트는 메타데이터 저장소일 뿐 서비스 도메인이 아님).
pub fn domains_from_token_uri(uri: &str) -> Vec<String> {
    let s = uri.trim();
    if s.is_empty() || s.len() > MAX_URI_BYTES {
        return Vec::new();
    }
    if !s.to_ascii_lowercase().starts_with("data:") {
        return Vec::new();
    }
    decode_data_uri(s)
        .map(|json| service_domains_from_registration(&json))
        .unwrap_or_default()
}

/// `data:` URI 등록 문서의 자기신고 이름을 추출한다(제어문자 제거·길이 제한, MCP 결과 전용).
pub fn name_from_token_uri(uri: &str) -> Option<String> {
    let s = uri.trim();
    if s.is_empty() || s.len() > MAX_URI_BYTES || !s.to_ascii_lowercase().starts_with("data:") {
        return None;
    }
    let json = decode_data_uri(s)?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    let name = v.get("name")?.as_str()?;
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// 두 주소 문자열이 대소문자 무관하게 일치하는지 판별한다(빈 값 제외).
fn same_addr(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && !b.is_empty() && a.eq_ignore_ascii_case(b)
}

/// 온체인 기록을 실제 결제 대상과 대조한다.
/// `resource`에는 서버 주장값이 아닌 실제 402 응답의 최종 URL을 넘겨야 한다.
pub fn trust_from(rec: &AgentRecord, pay_to: &str, resource: &str) -> AgentTrust {
    let wallet_check = if !rec.registered {
        "unknown"
    } else if rec.wallet.is_empty() {
        "unset"
    } else if same_addr(&rec.wallet, pay_to) {
        "match"
    } else {
        "differs"
    };

    let resource_domain = host_of(resource).unwrap_or_default();
    let domain_check =
        if !rec.registered || rec.service_domains.is_empty() || resource_domain.is_empty() {
            "unknown"
        } else if rec.service_domains.contains(&resource_domain) {
            "match"
        } else {
            "differs"
        };

    AgentTrust {
        agent_id: rec.agent_id,
        chain_id: rec.chain_id,
        registered: rec.registered,
        wallet: rec.wallet.clone(),
        wallet_check: wallet_check.to_string(),
        uri_domain: rec.uri_domain.clone(),
        resource_domain,
        domain_check: domain_check.to_string(),
        feedback_clients: rec.feedback_clients,
    }
}
