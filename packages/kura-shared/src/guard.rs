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
        || trimmed_host.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '/' | '?' | '#' | '@' | '*' | '\\' | ',')
        })
    {
        return Err("Invalid host".into());
    }
    // IPv6 주소는 대괄호 표현을 유지한다.
    let host_repr = if trimmed_host.starts_with('[') || trimmed_host.contains(':') {
        let inner = trimmed_host
            .strip_prefix('[')
            .map_or(Some(trimmed_host.as_str()), |v| v.strip_suffix(']'))
            .filter(|v| {
                !v.is_empty()
                    && v.contains(':')
                    && v.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
            })
            .ok_or("Invalid host")?;
        format!("[{inner}]")
    } else {
        // 와일드카드·유니코드 혼동을 막기 위해 ASCII 레이블(Punycode 포함)만 받는다.
        let label_ok = |l: &str| {
            !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        };
        if !trimmed_host.split('.').all(label_ok) {
            return Err("Invalid host".into());
        }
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

/// 호스트가 국제화 도메인(비-ASCII 또는 `xn--` Punycode 레이블)인지 판별한다.
/// 생김새가 비슷한 문자로 위장할 수 있어 원클릭 허용·자율 신뢰 매칭에서 뺀다.
pub fn host_is_idn_or_punycode(host: &str) -> bool {
    let host = host.trim();
    if host.starts_with('[') {
        return false;
    }
    let host = match host.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    host.split('.').any(|label| {
        !label.is_ascii()
            || label
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
    })
}

/// 정규화 origin(`scheme://host[:port]`)의 호스트가 국제화 도메인인지 판별한다.
pub fn origin_is_idn(origin: &str) -> bool {
    host_is_idn_or_punycode(origin_host(origin))
}

/// 허용 판매자 쌍 상한(체인·소유자별).
pub const MAX_TRUSTED_SELLERS: usize = 256;

/// x402 자율 결제 신뢰 단위. 정규화 origin과 고정 수취 주소가 모두 일치해야 한다.
#[derive(serde::Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrustedSeller {
    pub origin: String,
    pub pay_to: String,
}

// serde 기본 struct 역직렬화는 위치 기반 JSON 배열(["origin", "pay_to"])도 받으므로 객체 맵만 허용한다.
impl<'de> serde::Deserialize<'de> for TrustedSeller {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = TrustedSeller;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a trusted seller object with origin and pay_to")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let (mut origin, mut pay_to) = (None, None);
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "origin" => {
                            if origin.replace(map.next_value()?).is_some() {
                                return Err(A::Error::duplicate_field("origin"));
                            }
                        }
                        "pay_to" => {
                            if pay_to.replace(map.next_value()?).is_some() {
                                return Err(A::Error::duplicate_field("pay_to"));
                            }
                        }
                        other => return Err(A::Error::unknown_field(other, &["origin", "pay_to"])),
                    }
                }
                Ok(TrustedSeller {
                    origin: origin.ok_or_else(|| A::Error::missing_field("origin"))?,
                    pay_to: pay_to.ok_or_else(|| A::Error::missing_field("pay_to"))?,
                })
            }
        }
        d.deserialize_map(V)
    }
}

impl TrustedSeller {
    /// http(s) origin과 EVM 수취 주소를 정규화한다(국제화 도메인 거부).
    pub fn normalize(origin: &str, pay_to: &str) -> Result<Self, String> {
        let origin = crate::agent::normalize_seller(origin)?;
        if !origin.starts_with("http://") && !origin.starts_with("https://") {
            return Err("Seller must be an http(s) origin".into());
        }
        if origin_is_idn(&origin) {
            return Err("Internationalized domains cannot be trusted".into());
        }
        Ok(Self {
            origin,
            pay_to: normalize_evm_address(pay_to)?,
        })
    }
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
