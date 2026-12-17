// 상시 안전장치 공용 상수·EVM 주소·URL(origin/target) 정규화 규칙.

use crate::owner::WalletOwner;

/// 동일 결제·금액 변조·연타 검사 시간 창(초, 10분).
pub const REPEAT_WINDOW_SECS: u64 = 600;
/// 10분 창 내 기존 유효 결제 상한(4건 이상이면 5번째부터 연타 경고).
pub const RAPID_MAX: usize = 4;

/// 유사 주소 앞뒤 연속 일치 최소 hex 자리 수(0x 제외 40자리 기준).
pub const SIMILAR_MIN_EDGE: usize = 4;
/// 공통 `0000` 접두·접미 바니티 보정 시 요구하는 최소 일치 자리 수.
pub const SIMILAR_VANITY_EDGE: usize = 6;
/// 해밍 거리 기반 오타·변조 탐지 상한(1~2자리 차이).
pub const SIMILAR_MAX_TYPO_DIFF: usize = 2;
/// 화면에 표시할 유사 주소 최대 건수.
pub const SIMILAR_MAX_MATCHES: usize = 3;

/// 외부 응답 출처 추적 보관 시간(초, 15분).
pub const TAINT_TTL_SECS: u64 = 900;
/// 출처 추적 저장소 최대 항목 수.
pub const TAINT_MAX_ENTRIES: usize = 16;
/// 응답 본문 1건당 최대 스캔 바이트(512 KiB).
pub const TAINT_MAX_SCAN_BYTES: usize = 512 * 1024;
/// 항목당 고유 origin·주소 각각의 최대 기록 수.
pub const TAINT_MAX_ITEMS_PER_ENTRY: usize = 64;
/// `tainted_from` 문자열 최대 길이.
pub const TAINT_MAX_STR_CHARS: usize = 256;
/// 미래 시각 기록 허용 오차(초).
pub const TAINT_FUTURE_TOLERANCE_SECS: u64 = 60;

/// EVM 수취·지갑 주소를 정규화한다(`0x` + 소문자 40 hex, 영주소 거부).
pub fn normalize_evm_address(raw: &str) -> Result<String, String> {
    WalletOwner::parse(raw).map(|o| o.as_str().to_string())
}

/// 유효한 비-영주소 EVM 주소인지 판별한다.
pub fn is_valid_evm_address(raw: &str) -> bool {
    normalize_evm_address(raw).is_ok()
}

/// 파싱된 URL 구성 요소로 정규화된 origin(`scheme://host[:port]`)을 만든다.
/// `http`/`https`만 허용하고 userinfo 포함 URL은 거부한다.
pub fn normalize_origin_parts(
    scheme: &str,
    host: &str,
    port: Option<u16>,
    has_userinfo: bool,
) -> Result<String, String> {
    if has_userinfo {
        return Err("URL with userinfo is not allowed".into());
    }
    let scheme = scheme.trim().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("Only http/https schemes are allowed".into());
    }
    let trimmed_host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed_host.is_empty()
        || trimmed_host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@'))
    {
        return Err("Invalid host".into());
    }
    // IPv6 주소는 대괄호 표현을 유지한다.
    let host_repr = if trimmed_host.contains(':') && !trimmed_host.starts_with('[') {
        format!("[{trimmed_host}]")
    } else {
        trimmed_host
    };
    let explicit_port = match (scheme.as_str(), port) {
        ("http", Some(80)) | ("https", Some(443)) => None,
        (_, p) => p,
    };
    match explicit_port {
        Some(p) => Ok(format!("{scheme}://{host_repr}:{p}")),
        None => Ok(format!("{scheme}://{host_repr}")),
    }
}

/// 정규화된 origin과 path로 금액 변조 비교용 대상 문자열(`origin + path`)을 만든다.
/// 경로 대소문자는 유지하고 끝의 `/`만 제거한다(query·fragment 제외).
pub fn normalize_target_parts(origin: &str, path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        origin.to_string()
    } else if trimmed.starts_with('/') {
        format!("{origin}{trimmed}")
    } else {
        format!("{origin}/{trimmed}")
    }
}

/// 정규화된 origin 문자열(`scheme://host[:port]`)의 표시용 host[:port] 부분을 반환한다.
pub fn origin_host(origin: &str) -> &str {
    origin
        .split_once("://")
        .map_or(origin, |(_, rest)| rest)
}

/// 방향 제어문자·제어문자가 포함됐는지 검사한다(UI/IPC 문자열 위생 검사용).
pub fn has_unsafe_control_chars(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    })
}

/// 표시용 라벨에서 제어문자·방향 제어문자를 제거하고 최대 글자 수로 자른다.
pub fn sanitize_display_label(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}
