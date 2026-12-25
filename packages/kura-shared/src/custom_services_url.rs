// 사용자 x402 서비스용 공개 HTTPS URL 검증기(userinfo·로컬/사설 IP·예약 도메인·비-HTTPS 차단).

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::guard::normalize_origin_parts;

const MAX_URL_CHARS: usize = 512;

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_cgnat = o[0] == 100 && (64..=127).contains(&o[1]);
    let is_bench = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let is_reserved = o[0] >= 240;
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
        || is_bench
        || is_reserved
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    let is_doc = seg0 == 0x2001 && ip.segments()[1] == 0x0db8;
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
        || is_doc
}

fn is_disallowed_host(bare_host: &str) -> bool {
    if let Ok(v4) = bare_host.parse::<Ipv4Addr>() {
        return is_disallowed_ipv4(v4);
    }
    let unbracketed = bare_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(bare_host);
    if let Ok(v6) = unbracketed.parse::<Ipv6Addr>() {
        return is_disallowed_ipv6(v6);
    }
    // 공개 최상위 도메인(TLD)은 순수 숫자나 16진(0x...) 리터럴이 될 수 없다(127.1 · 0x7f.0.0.1 등 우회 차단).
    let last_label = bare_host.rsplit('.').next().unwrap_or("");
    let numeric_or_hex_tld = !last_label.is_empty()
        && (last_label.bytes().all(|b| b.is_ascii_digit())
            || (last_label.len() > 2
                && last_label[..2].eq_ignore_ascii_case("0x")
                && last_label[2..].bytes().all(|b| b.is_ascii_hexdigit())));
    // 공개 도메인만 허용한다(단일 레이블·로컬 예약 도메인·비표준 IP 표기 차단).
    !bare_host.contains('.')
        || numeric_or_hex_tld
        || bare_host == "localhost"
        || bare_host.ends_with(".localhost")
        || bare_host.ends_with(".local")
        || bare_host.ends_with(".internal")
        || bare_host.ends_with(".home.arpa")
}

/// HTTPS 공개 URL을 검증하고 `(정규화 origin, 정규화 url)`을 반환한다.
/// userinfo·제어문자·공백·프래그먼트·로컬/사설 호스트·비-HTTPS를 차단한다.
pub fn validate_public_https_url(raw: &str) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL is required".into());
    }
    if trimmed.chars().count() > MAX_URL_CHARS {
        return Err(format!("URL exceeds {MAX_URL_CHARS} characters"));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL must not contain spaces or control characters".into());
    }
    let Some(rest) = trimmed
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .and_then(|_| trimmed.get(8..))
    else {
        return Err("URL must start with https://".into());
    };
    if rest.contains('#') {
        return Err("URL must not contain a fragment (#)".into());
    }
    let split_idx = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..split_idx];
    let suffix = &rest[split_idx..];
    if authority.is_empty() {
        return Err("URL host is missing".into());
    }
    if authority.contains('@') {
        return Err("URL with userinfo is not allowed".into());
    }
    let (host, port) = if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err("Invalid IPv6 host".into());
        };
        let h = &authority[..=end];
        let after = &authority[end + 1..];
        let p = if after.is_empty() {
            None
        } else if let Some(port_str) = after.strip_prefix(':') {
            let parsed = port_str
                .parse::<u16>()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| "Invalid URL port".to_string())?;
            Some(parsed)
        } else {
            return Err("Invalid IPv6 authority".into());
        };
        (h, p)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        let parsed = port_str
            .parse::<u16>()
            .ok()
            .filter(|&v| v > 0)
            .ok_or_else(|| "Invalid URL port".to_string())?;
        (h, Some(parsed))
    } else {
        (authority, None)
    };

    let origin = normalize_origin_parts("https", host, port, false)?;
    let origin_host_only = origin.strip_prefix("https://").unwrap_or(&origin);
    let bare_host = if origin_host_only.starts_with('[') {
        origin_host_only
            .find(']')
            .map_or(origin_host_only, |i| &origin_host_only[..=i])
    } else {
        origin_host_only
            .split_once(':')
            .map_or(origin_host_only, |(h, _)| h)
    };
    if is_disallowed_host(bare_host) {
        return Err("Local or private host is not allowed".into());
    }

    let normalized_suffix = if suffix.starts_with('?') {
        format!("/{suffix}")
    } else {
        suffix.to_string()
    };
    let url = format!("{origin}{normalized_suffix}");
    Ok((origin, url))
}
