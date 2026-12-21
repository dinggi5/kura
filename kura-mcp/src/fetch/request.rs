// x402_fetch HTTP 요청 검증과 reqwest 요청 조립.
// 첫 요청과 결제 재요청이 동일한 method·headers·body를 보내도록 단일 구조체로 고정한다.

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::Method;

use crate::{tf, ts};

/// 요청 JSON body 크기 상한(바이트).
pub const MAX_REQUEST_BODY_BYTES: usize = 256 * 1024;

/// 호출자가 설정할 수 없는 예약 헤더(소문자). 결제·전송·연결 제어 헤더 충돌을 막는다.
const RESERVED_HEADERS: &[&str] = &[
    "payment-signature",
    "x-payment",
    "payment-required",
    "payment-response",
    "x-payment-response",
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authorization",
    "te",
    "trailer",
    "upgrade",
    "expect",
    // 클라이언트에 자동 압축 해제가 없으므로 압축 응답을 방지한다.
    "accept-encoding",
];

/// 허용하는 HTTP method 목록(HEAD는 본문이 없어 제외).
const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE"];

/// 첫 요청과 결제 재요청에 동일하게 적용되는 검증된 HTTP 요청.
#[derive(Clone, Debug, PartialEq)]
pub struct FetchRequest {
    pub method: Method,
    /// 검증된 요청 헤더(body가 있고 Content-Type이 없으면 `application/json` 포함).
    pub headers: Vec<(HeaderName, HeaderValue)>,
    /// 직렬화된 JSON body 바이트.
    pub body: Option<Vec<u8>>,
}

impl Default for FetchRequest {
    fn default() -> Self {
        Self::get()
    }
}

impl FetchRequest {
    /// 헤더·본문 없는 기본 GET 요청을 만든다.
    pub fn get() -> Self {
        Self {
            method: Method::GET,
            headers: Vec::new(),
            body: None,
        }
    }

    /// 호출자 입력을 검증해 요청을 생성한다(유효하지 않은 값은 무시하지 않고 거부).
    pub fn build(
        method: Option<&str>,
        headers: &[(String, String)],
        body: Option<&serde_json::Value>,
    ) -> Result<Self, String> {
        let method = match method {
            None => Method::GET,
            Some(m) => {
                let up = m.trim().to_ascii_uppercase();
                if !METHODS.contains(&up.as_str()) {
                    return Err(tf!(
                        "method 는 GET·POST·PUT·PATCH·DELETE 중 하나여야 합니다: {m:?}",
                        "method must be one of GET, POST, PUT, PATCH, DELETE: {m:?}"
                    ));
                }
                Method::from_bytes(up.as_bytes()).map_err(|_| {
                    tf!(
                        "method 를 읽지 못했습니다: {m:?}",
                        "Couldn't read the method: {m:?}"
                    )
                })?
            }
        };

        let body = match body {
            None | Some(serde_json::Value::Null) => None,
            Some(v @ serde_json::Value::Object(_)) => {
                if method == Method::GET {
                    return Err(ts!(
                        "GET 요청에는 body 를 실을 수 없습니다. body 를 보내려면 method 를 POST 등으로 지정하십시오.",
                        "A GET request can't carry a body. Set method (for example POST) to send one."
                    )
                    .into());
                }
                let bytes = serde_json::to_vec(v).map_err(|e| {
                    tf!(
                        "body 를 JSON 으로 만들지 못했습니다: {e}",
                        "Couldn't serialize the body as JSON: {e}"
                    )
                })?;
                if bytes.len() > MAX_REQUEST_BODY_BYTES {
                    return Err(tf!(
                        "body 가 너무 큽니다({} 바이트, 최대 {}).",
                        "The body is too large ({} bytes, max {}).",
                        bytes.len(),
                        MAX_REQUEST_BODY_BYTES
                    ));
                }
                Some(bytes)
            }
            Some(_) => {
                return Err(ts!(
                    "body 는 JSON 객체({ ... })여야 합니다.",
                    "body must be a JSON object ({ ... })."
                )
                .into())
            }
        };

        let mut out: Vec<(HeaderName, HeaderValue)> = Vec::new();
        for (k, v) in headers {
            let name = HeaderName::from_bytes(k.trim().as_bytes()).map_err(|_| {
                tf!(
                    "헤더 이름을 읽지 못했습니다: {k:?}",
                    "Invalid header name: {k:?}"
                )
            })?;
            if RESERVED_HEADERS.contains(&name.as_str()) {
                return Err(tf!(
                    "이 헤더는 지갑이 정합니다 — 빼고 다시 요청하십시오: {}",
                    "This header is set by the wallet — leave it out and try again: {}",
                    name.as_str()
                ));
            }
            if out.iter().any(|(n, _)| *n == name) {
                return Err(tf!(
                    "같은 헤더가 두 번 왔습니다: {}",
                    "The same header was given twice: {}",
                    name.as_str()
                ));
            }
            let value = HeaderValue::from_str(v.trim()).map_err(|_| {
                tf!(
                    "헤더 값을 읽지 못했습니다({}): 줄바꿈·제어 문자는 넣을 수 없습니다.",
                    "Invalid value for header {}: no line breaks or control characters.",
                    name.as_str()
                )
            })?;
            out.push((name, value));
        }
        if body.is_some() && !out.iter().any(|(n, _)| *n == CONTENT_TYPE) {
            out.push((CONTENT_TYPE, HeaderValue::from_static("application/json")));
        }

        Ok(Self {
            method,
            headers: out,
            body,
        })
    }

    /// 옵션 없는 기본 GET인지 판별한다(이 경우에만 첫 요청에서 리다이렉트를 따른다).
    pub fn is_plain_get(&self) -> bool {
        self.method == Method::GET && self.headers.is_empty() && self.body.is_none()
    }

    /// 첫 요청과 결제 재요청이 공통으로 사용하는 reqwest 요청 조립기.
    pub fn apply(&self, client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
        let mut headers = HeaderMap::new();
        for (n, v) in &self.headers {
            headers.insert(n.clone(), v.clone());
        }
        let mut b = client.request(self.method.clone(), url).headers(headers);
        if let Some(body) = &self.body {
            b = b.body(body.clone());
        }
        b
    }
}
