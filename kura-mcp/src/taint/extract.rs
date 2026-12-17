use kura_shared::{
    normalize_evm_address, normalize_origin_parts, ResponseTaint, TAINT_MAX_ITEMS_PER_ENTRY,
    TAINT_MAX_SCAN_BYTES, TAINT_MAX_STR_CHARS,
};
use reqwest::Url;
use serde_json::Value;

pub(super) fn origin(url: &Url) -> Option<String> {
    // 외부 링크에 포함된 인증 정보는 버리고 실제 호스트만 비교한다.
    normalize_origin_parts(url.scheme(), url.host_str()?, url.port(), false).ok()
}

pub(super) fn entry(source: String, now: u64) -> ResponseTaint {
    ResponseTaint {
        source_origin: source,
        at_secs: now,
        cross_origins: Vec::new(),
        addresses: Vec::new(),
        from_redirect: false,
        partial: false,
    }
}

fn push(items: &mut Vec<String>, value: String, partial: &mut bool) {
    if items.contains(&value) {
        return;
    }
    if items.len() == TAINT_MAX_ITEMS_PER_ENTRY || value.len() > TAINT_MAX_STR_CHARS {
        *partial = true;
    } else {
        items.push(value);
    }
}

pub(super) fn scan(out: &mut ResponseTaint, bytes: &[u8]) {
    let mut prefix = &bytes[..bytes.len().min(TAINT_MAX_SCAN_BYTES)];
    out.partial |= prefix.len() < bytes.len();
    if let Err(e) = std::str::from_utf8(prefix) {
        out.partial = true;
        if e.error_len().is_none() {
            prefix = &prefix[..e.valid_up_to()];
        }
    }
    let text = String::from_utf8_lossy(prefix);
    scan_text(out, &text);
    if text.contains("\\u") || text.contains("\\/") {
        if let Ok(json) = serde_json::from_str::<Value>(&text) {
            scan_json(out, &json);
        }
    }
}

fn scan_json(out: &mut ResponseTaint, v: &Value) {
    match v {
        Value::String(s) => scan_text(out, s),
        Value::Array(a) => a.iter().for_each(|v| scan_json(out, v)),
        Value::Object(m) => {
            for (k, v) in m {
                scan_text(out, k);
                scan_json(out, v);
            }
        }
        _ => {}
    }
}

fn scan_text(out: &mut ResponseTaint, text: &str) {
    let text = if text.contains("\\/") {
        std::borrow::Cow::Owned(text.replace("\\/", "/"))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    tokens(out, &text);
    if text.contains('%') {
        let mut decoded = Vec::with_capacity(text.len());
        let mut rest = text.as_bytes();
        while let Some((&b, tail)) = rest.split_first() {
            if b == b'%' && tail.len() >= 2 {
                if let (Some(hi), Some(lo)) = (
                    (tail[0] as char).to_digit(16),
                    (tail[1] as char).to_digit(16),
                ) {
                    decoded.push((hi * 16 + lo) as u8);
                    rest = &tail[2..];
                    continue;
                }
            }
            decoded.push(b);
            rest = tail;
        }
        tokens(out, &String::from_utf8_lossy(&decoded));
    }
}

fn word(b: &u8) -> bool {
    b.is_ascii_alphanumeric() || *b == b'_'
}

fn tokens(out: &mut ResponseTaint, text: &str) {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut authority_end = 0;
    while i < bytes.len() {
        let tail = &bytes[i..];
        let prev = i.checked_sub(1).and_then(|j| bytes.get(j));
        if tail[0] == b'0' && !prev.is_some_and(word) && !tail.get(42).is_some_and(word) {
            if let Some(addr) = text
                .get(i..i + 42)
                .and_then(|s| normalize_evm_address(s).ok())
            {
                push(&mut out.addresses, addr, &mut out.partial);
                i += 42;
                continue;
            }
        }
        // authority까지만 소비해 경로·쿼리·Markdown 안의 다음 URL도 찾는다.
        let prefix = if tail
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
        {
            Some(("https", 8))
        } else if tail
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
        {
            Some(("http", 7))
        } else if tail.starts_with(b"//") && prev != Some(&b':') {
            Some((
                if out.source_origin.starts_with("http:") {
                    "http"
                } else {
                    "https"
                },
                2,
            ))
        } else {
            None
        };
        if let Some((scheme, len)) = prefix {
            let rest = &text[i + len..];
            let authority = rest
                .split(|c: char| c.is_whitespace() || "/?#\\<>\"'`(),;{}&|".contains(c))
                .next()
                .unwrap_or_default();
            let authority = if authority.contains('[') {
                authority
            } else {
                authority.trim_end_matches(']')
            };
            authority_end = i + len + authority.len();
            add_origin(out, scheme, authority);
            if scheme == "http" && len == 2 {
                add_origin(out, "https", authority);
            }
            i += len;
            continue;
        }
        if i >= authority_end
            && tail[0].is_ascii_alphanumeric()
            && !prev.is_some_and(|b| word(b) || b"@.-/%\\".contains(b))
        {
            let n = tail
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
                .count();
            let domain = text[i..i + n].trim_end_matches('.');
            if bare_domain(domain) {
                let end = match tail.get(n..) {
                    Some([b':', digit, ..]) if digit.is_ascii_digit() => {
                        n + 1
                            + tail[n + 1..]
                                .iter()
                                .take_while(|b| b.is_ascii_digit())
                                .count()
                    }
                    _ => n,
                };
                if !tail.get(end).is_some_and(|b| word(b) || *b == b'@') {
                    // URL 파서가 범위를 벗어난 포트를 거부하고 스킴별 기본 포트를 제거한다.
                    let authority = &text[i..i + end];
                    add_origin(out, "https", authority);
                    if out.source_origin.starts_with("http:") {
                        add_origin(out, "http", authority);
                    }
                }
            }
        }
        i += 1;
    }
}

fn bare_domain(domain: &str) -> bool {
    let Some((_, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    domain.len() <= 253
        && tld.len() >= 2
        && tld.as_bytes()[0].is_ascii_alphabetic()
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len()) && !label.starts_with('-') && !label.ends_with('-')
        })
}

fn add_origin(out: &mut ResponseTaint, scheme: &str, authority: &str) {
    if authority.is_empty() {
        return;
    }
    if let Some(value) = Url::parse(&format!("{scheme}://{authority}"))
        .ok()
        .as_ref()
        .and_then(origin)
    {
        if value != out.source_origin {
            push(&mut out.cross_origins, value, &mut out.partial);
        }
    }
}
