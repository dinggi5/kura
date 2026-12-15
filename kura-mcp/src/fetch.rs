// x402_fetch 요청 조립과 응답 처리.
//
// - 요청: `FetchRequest` 하나로 첫 요청과 결제 재요청을 조립해 승인한 요청과 동일한 method·headers·body를 보장한다.
// - 응답: 텍스트·JSON은 본문으로 반환하고(길이 상한 초과 시 전체를 파일 저장), 바이너리는 파일로 저장한다.

use std::path::{Path, PathBuf};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::Method;

use crate::{tf, ts};

/// 요청 JSON body 크기 상한(바이트).
pub const MAX_REQUEST_BODY_BYTES: usize = 256 * 1024;

/// 응답 스트리밍 읽기 상한(바이트, 메모리 보호).
pub const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

/// 반환 텍스트 문자 수 상한(초과 시 전체 본문을 파일로 저장).
pub const MAX_BODY_CHARS: usize = 100_000;

/// MCP image content 첨부용 원본 이미지 크기 상한(바이트).
pub const MAX_INLINE_IMAGE_BYTES: usize = 3 * 1024 * 1024;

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
                        "method 는 GET·POST·PUT·PATCH·DELETE 중 하나여야 해요: {m:?}",
                        "method must be one of GET, POST, PUT, PATCH, DELETE: {m:?}"
                    ));
                }
                Method::from_bytes(up.as_bytes()).map_err(|_| {
                    tf!(
                        "method 를 읽지 못했어요: {m:?}",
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
                        "GET 요청엔 body 를 실을 수 없어요. body 를 보내려면 method 를 POST 등으로 지정하세요.",
                        "A GET request can't carry a body. Set method (for example POST) to send one."
                    )
                    .into());
                }
                let bytes = serde_json::to_vec(v).map_err(|e| {
                    tf!(
                        "body 를 JSON 으로 만들지 못했어요: {e}",
                        "Couldn't serialize the body as JSON: {e}"
                    )
                })?;
                if bytes.len() > MAX_REQUEST_BODY_BYTES {
                    return Err(tf!(
                        "body 가 너무 커요({} 바이트, 최대 {}).",
                        "The body is too large ({} bytes, max {}).",
                        bytes.len(),
                        MAX_REQUEST_BODY_BYTES
                    ));
                }
                Some(bytes)
            }
            Some(_) => {
                return Err(ts!(
                    "body 는 JSON 객체({ ... })여야 해요.",
                    "body must be a JSON object ({ ... })."
                )
                .into())
            }
        };

        let mut out: Vec<(HeaderName, HeaderValue)> = Vec::new();
        for (k, v) in headers {
            let name = HeaderName::from_bytes(k.trim().as_bytes()).map_err(|_| {
                tf!(
                    "헤더 이름을 읽지 못했어요: {k:?}",
                    "Invalid header name: {k:?}"
                )
            })?;
            if RESERVED_HEADERS.contains(&name.as_str()) {
                return Err(tf!(
                    "이 헤더는 지갑이 정해요 — 빼고 다시 요청하세요: {}",
                    "This header is set by the wallet — leave it out and try again: {}",
                    name.as_str()
                ));
            }
            if out.iter().any(|(n, _)| *n == name) {
                return Err(tf!(
                    "같은 헤더가 두 번 왔어요: {}",
                    "The same header was given twice: {}",
                    name.as_str()
                ));
            }
            let value = HeaderValue::from_str(v.trim()).map_err(|_| {
                tf!(
                    "헤더 값을 읽지 못했어요({}): 줄바꿈·제어 문자는 넣을 수 없어요.",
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

/// MCP image content 첨부용 이미지 데이터.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineImage {
    pub mime: String,
    pub data: Vec<u8>,
}

/// HTTP 응답 분류 결과(본문 텍스트·저장 파일·인라인 이미지).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FetchedBody {
    /// 반환용 텍스트(바이너리인 경우 저장 안내 문구).
    pub text: String,
    /// 소문자 MIME 타입(파라미터 제외, 없으면 빈 문자열).
    pub content_type: String,
    /// 읽은 응답 크기(바이트).
    pub bytes: usize,
    /// 파일 저장 경로(미저장 시 빈 문자열).
    pub saved_file: String,
    /// 저장이 `SAVE_WAIT` 내에 끝나지 않았을 때 쓰기 진행 중인 대상 경로.
    pub saving_file: String,
    /// 보존이 필요한 내용(바이너리·잘린 텍스트)의 파일 저장 실패 여부(재결제 경고 판별용).
    pub save_failed: bool,
    /// 인라인 첨부 대상 이미지(크기·MIME 조건 충족 시).
    pub image: Option<InlineImage>,
    /// 연결 끊김 또는 크기 상한 도달로 응답을 끝까지 받지 못했는지 여부.
    pub incomplete: bool,
}

impl FetchedBody {
    /// 텍스트 본문만 담은 응답을 만든다.
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            ..Self::default()
        }
    }
}

/// `Content-Type` 헤더에서 파라미터를 제외한 소문자 MIME을 추출한다.
pub fn mime_of(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// 텍스트 본문으로 반환할 MIME인지 판별한다.
fn is_textual(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime == "application/json"
        || mime.ends_with("+json")
        || mime == "application/xml"
        || mime.ends_with("+xml")
        || mime == "application/javascript"
        || mime == "application/x-ndjson"
        || mime == "application/x-www-form-urlencoded"
}

/// MCP image content로 첨부할 수 있는 이미지 MIME인지 판별한다.
fn inline_image_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// MIME 기반 저장 파일 확장자(경로 조작 방지를 위해 서버 파일명은 사용하지 않음).
fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "application/pdf" => "pdf",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/ogg" => "ogg",
        "video/mp4" => "mp4",
        "text/csv" => "csv",
        "text/html" => "html",
        "text/markdown" => "md",
        m if m == "application/json" || m.ends_with("+json") => "json",
        m if m.starts_with("text/") => "txt",
        _ => "bin",
    }
}

/// 저장 폴더 후보 목록(`KURA_DOWNLOAD_DIR` > `~/Downloads/Kura` > `~/.jigap/downloads`).
fn download_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Some(d) = std::env::var_os("KURA_DOWNLOAD_DIR").filter(|v| !v.is_empty()) {
        // 환경변수가 지정되면 폴백 없이 해당 폴더만 사용한다.
        dirs_out.push(PathBuf::from(d));
        return dirs_out;
    }
    if let Some(d) = dirs::download_dir() {
        dirs_out.push(d.join("Kura"));
    }
    if let Ok(j) = crate::wallet::jigap_dir() {
        dirs_out.push(j.join("downloads"));
    }
    dirs_out
}

/// 저장 지연 시 현재 쓰기 대상 경로를 전달하기 위한 공유 슬롯.
type Trying = std::sync::Arc<std::sync::Mutex<Option<PathBuf>>>;

/// 새 파일에 바이트를 저장한다(덮어쓰기 금지, 실패 시 다음 후보 폴더 시도).
/// `trying`이 있으면 쓰기 전에 대상 경로를 기록해 권한 대기 타임아웃 시 안내한다.
fn save_bytes(bytes: &[u8], ext: &str, trying: Option<&Trying>) -> Result<PathBuf, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let mut last_err = ts!("저장할 폴더가 없어요", "No folder to save into").to_string();
    for dir in download_dirs() {
        for attempt in 0..8u32 {
            let name = format!(
                "kura-{}-{:06}{}.{ext}",
                now.as_secs(),
                now.subsec_micros(),
                if attempt == 0 {
                    String::new()
                } else {
                    format!("-{attempt}")
                }
            );
            let path = dir.join(name);
            if let Some(t) = trying {
                if let Ok(mut g) = t.lock() {
                    *g = Some(path.clone());
                }
            }
            match write_new(&dir, &path, bytes) {
                Ok(p) => return Ok(p),
                Err(WriteErr::Exists) => continue,
                Err(WriteErr::Other(e)) => {
                    last_err = e;
                    break;
                }
            }
        }
    }
    Err(last_err)
}

enum WriteErr {
    Exists,
    Other(String),
}

fn write_new(dir: &Path, path: &Path, bytes: &[u8]) -> Result<PathBuf, WriteErr> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| WriteErr::Other(e.to_string()))?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    // 생성 시점에 0600으로 열어 생성-chmod 사이 권한 노출 창을 제거한다.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(WriteErr::Exists),
        Err(e) => return Err(WriteErr::Other(e.to_string())),
    };
    if let Err(e) = f.write_all(bytes) {
        let _ = std::fs::remove_file(path);
        return Err(WriteErr::Other(e.to_string()));
    }
    mark_quarantine(path);
    Ok(path.to_path_buf())
}

/// macOS에서 다운로드 파일에 `com.apple.quarantine` 속성을 부여한다(실패해도 저장 유지).
#[cfg(target_os = "macos")]
fn mark_quarantine(path: &Path) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = std::process::Command::new("/usr/bin/xattr")
        .arg("-w")
        .arg("com.apple.quarantine")
        .arg(format!("0081;{secs:x};Kura;"))
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(target_os = "macos"))]
fn mark_quarantine(_path: &Path) {}

/// 응답 본문을 `cap` 바이트까지만 스트리밍으로 읽는다. 반환: (읽은 바이트, 상한 초과 여부).
pub async fn read_limited(resp: reqwest::Response, cap: usize) -> Result<(Vec<u8>, bool), String> {
    match read_partial(resp, cap).await {
        (buf, truncated, None) => Ok((buf, truncated)),
        (_, _, Some(e)) => Err(e),
    }
}

/// `read_limited`와 같되 중간 읽기 오류가 나도 이미 받은 바이트를 보존한다.
async fn read_partial(mut resp: reqwest::Response, cap: usize) -> (Vec<u8>, bool, Option<String>) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if buf.len() + chunk.len() > cap {
                    buf.extend_from_slice(&chunk[..cap - buf.len()]);
                    return (buf, true, None);
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(None) => return (buf, false, None),
            Err(e) => {
                return (
                    buf,
                    false,
                    Some(tf!("본문 읽기 실패: {e}", "Couldn't read the body: {e}")),
                )
            }
        }
    }
}

/// 파일 저장 대기 상한(macOS 폴더 접근 권한 대화상자 등으로 인한 무기한 블록 방지).
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// 응답 본문을 읽어 `FetchedBody`로 분류한다.
/// 결제 후 호출되므로 읽기·저장 실패 시에도 `Err`를 내지 않고 본문·플래그로 보고한다.
pub async fn read_response(resp: reqwest::Response) -> FetchedBody {
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(mime_of)
        .unwrap_or_default();
    let (bytes, truncated, read_err) = read_partial(resp, MAX_RESPONSE_BYTES).await;
    // 파일 쓰기는 권한 프롬프트 등으로 블로킹될 수 있어 별도 스레드에서 타임아웃을 두고 실행한다.
    let ct = content_type.clone();
    let len = bytes.len();
    let trying: Trying = Default::default();
    let t = trying.clone();
    let mut body = match tokio::time::timeout(
        SAVE_WAIT,
        tokio::task::spawn_blocking(move || classify_tracked(ct, bytes, truncated, Some(&t))),
    )
    .await
    {
        Ok(Ok(b)) => b,
        _ => {
            let mut b = late_save_body(
                content_type,
                len,
                trying.lock().ok().and_then(|g| g.clone()),
            );
            // 크기 상한 초과 응답은 저장 지연과 무관하게 불완전으로 표시한다.
            b.incomplete = truncated;
            b
        }
    };
    if let Some(e) = read_err {
        body.incomplete = true;
        body.text.push_str(&tf!(
            "\n…(응답을 끝까지 받지 못했어요: {e})",
            "\n…(the response didn't arrive in full: {e})"
        ));
    }
    body
}

/// 저장이 `SAVE_WAIT`을 초과했을 때의 응답을 생성한다(백그라운드 저장은 계속 진행).
fn late_save_body(content_type: String, len: usize, trying: Option<PathBuf>) -> FetchedBody {
    let Some(path) = trying else {
        return FetchedBody {
            text: tf!(
                "({len} 바이트를 받았는데 파일 저장이 끝나지 않았어요. macOS 가 다운로드 폴더 접근을 묻고 있으면 허용해 주세요.)",
                "(Received {len} bytes, but saving the file didn't finish. If macOS is asking for access to the Downloads folder, allow it.)"
            ),
            content_type,
            bytes: len,
            ..FetchedBody::default()
        };
    };
    // 현재 폴더 접근이 거부되면 `save_bytes`가 다음 후보 폴더에 같은 파일명으로 재시도한다.
    let shown = path.display().to_string();
    let name = path.file_name().map(PathBuf::from).unwrap_or_default();
    let dirs = download_dirs();
    let later: Vec<String> = dirs
        .iter()
        .skip_while(|d| !path.starts_with(d))
        .skip(1)
        .map(|d| d.join(&name).display().to_string())
        .collect();
    let mut text = tf!(
        "({len} 바이트를 받았어요. 파일 저장이 아직 안 끝났어요 — 끝나면 여기 생겨요: {shown}. macOS 가 다운로드 폴더 접근을 묻고 있으면 허용해 주세요.",
        "(Received {len} bytes. Saving the file hasn't finished yet — when it does, it will be at: {shown}. If macOS is asking for access to the Downloads folder, allow it."
    );
    if let Some(alt) = later.first() {
        text.push_str(&tf!(
            " 거절하면 여기 저장해요: {alt}",
            " If access is denied, it goes here instead: {alt}"
        ));
    }
    text.push(')');
    FetchedBody {
        text,
        content_type,
        bytes: len,
        saving_file: shown,
        ..FetchedBody::default()
    }
}

/// 수신 바이트를 텍스트·파일·인라인 이미지로 분류한다.
pub fn classify(content_type: String, bytes: Vec<u8>, truncated: bool) -> FetchedBody {
    classify_tracked(content_type, bytes, truncated, None)
}

fn classify_tracked(
    content_type: String,
    bytes: Vec<u8>,
    truncated: bool,
    trying: Option<&Trying>,
) -> FetchedBody {
    let len = bytes.len();
    let textual = if content_type.is_empty() {
        std::str::from_utf8(&bytes).is_ok()
    } else {
        is_textual(&content_type)
    };

    if textual {
        let full = String::from_utf8_lossy(&bytes).into_owned();
        let over_chars = full.chars().count() > MAX_BODY_CHARS;
        let mut text = if over_chars {
            full.chars().take(MAX_BODY_CHARS).collect()
        } else {
            full
        };
        let mut saved_file = String::new();
        let mut save_failed = false;
        if over_chars || truncated {
            if truncated {
                text.push_str(&tf!(
                    "\n…(응답이 {}MB를 넘어 거기까지만 받았어요)",
                    "\n…(the response was over {} MB — only that much was read)",
                    MAX_RESPONSE_BYTES / (1024 * 1024)
                ));
            }
            match save_bytes(&bytes, extension_for(&content_type), trying) {
                Ok(p) => {
                    saved_file = p.display().to_string();
                    text.push_str(&tf!(
                        "\n…(본문이 길어 잘랐어요 — 받은 전체는 파일에 있어요: {saved_file})",
                        "\n…(body truncated — everything received is in this file: {saved_file})"
                    ));
                }
                Err(e) => {
                    save_failed = true;
                    text.push_str(&tf!(
                        "\n…(본문이 길어 잘랐어요. 전체를 파일로 남기지 못했어요: {e})",
                        "\n…(body truncated, and saving the full body failed: {e})"
                    ))
                }
            }
        }
        return FetchedBody {
            text,
            content_type,
            bytes: len,
            saved_file,
            saving_file: String::new(),
            save_failed,
            image: None,
            // 상한에서 잘린 응답은 불완전으로 표시해 결제 후 재시도 경고를 붙인다.
            incomplete: truncated,
        };
    }

    let shown_type = if content_type.is_empty() {
        "application/octet-stream".to_string()
    } else {
        content_type.clone()
    };
    // 상한을 초과해 잘린 바이너리는 손상되므로 저장하지 않는다.
    if truncated {
        return FetchedBody {
            text: tf!(
                "({shown_type} 응답이 {}MB를 넘어 받지 못했어요.)",
                "(The {shown_type} response was over {} MB, so it wasn't kept.)",
                MAX_RESPONSE_BYTES / (1024 * 1024)
            ),
            content_type,
            bytes: len,
            incomplete: true,
            ..FetchedBody::default()
        };
    }
    let image =
        (inline_image_mime(&content_type) && len <= MAX_INLINE_IMAGE_BYTES).then(|| InlineImage {
            mime: content_type.clone(),
            data: bytes.clone(),
        });
    let (text, saved_file, save_failed) = match save_bytes(&bytes, extension_for(&content_type), trying) {
        Ok(p) => {
            let path = p.display().to_string();
            (
                tf!(
                    "({shown_type} · {len} 바이트 — 파일로 저장했어요: {path})",
                    "({shown_type} · {len} bytes — saved to: {path})"
                ),
                path,
                false,
            )
        }
        Err(e) => (
            tf!(
                "({shown_type} · {len} 바이트 — 파일로 저장하지 못했어요: {e})",
                "({shown_type} · {len} bytes — couldn't save it to a file: {e})"
            ),
            String::new(),
            true,
        ),
    };
    FetchedBody {
        text,
        content_type,
        bytes: len,
        saved_file,
        saving_file: String::new(),
        save_failed,
        image,
        incomplete: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(k: &str, v: &str) -> (String, String) {
        (k.into(), v.into())
    }

    #[test]
    fn default_is_plain_get() {
        let r = FetchRequest::build(None, &[], None).unwrap();
        assert_eq!(r, FetchRequest::get());
        assert!(r.is_plain_get());
    }

    #[test]
    fn post_json_body_gets_content_type() {
        let body = serde_json::json!({"query": "x402"});
        let r = FetchRequest::build(Some("post"), &[], Some(&body)).unwrap();
        assert_eq!(r.method, Method::POST);
        assert_eq!(r.body.as_deref(), Some(br#"{"query":"x402"}"#.as_slice()));
        assert_eq!(
            r.headers,
            vec![(CONTENT_TYPE, HeaderValue::from_static("application/json"))]
        );
        assert!(!r.is_plain_get());
        // 호출자가 지정한 Content-Type은 덮어쓰지 않는다.
        let r = FetchRequest::build(
            Some("POST"),
            &[h("Content-Type", "application/json; charset=utf-8")],
            Some(&body),
        )
        .unwrap();
        assert_eq!(r.headers.len(), 1);
        assert_eq!(r.headers[0].1, "application/json; charset=utf-8");
    }

    /// 유효하지 않은 method·body·headers는 무시하지 않고 오류로 거부한다.
    #[test]
    fn unreadable_inputs_are_refused() {
        let obj = serde_json::json!({"a": 1});
        assert!(FetchRequest::build(Some("HEAD"), &[], None).is_err());
        assert!(FetchRequest::build(Some("TRACE"), &[], None).is_err());
        assert!(FetchRequest::build(Some(""), &[], None).is_err());
        assert!(FetchRequest::build(Some("GET"), &[], Some(&obj)).is_err());
        assert!(FetchRequest::build(None, &[], Some(&obj)).is_err());
        assert!(FetchRequest::build(Some("POST"), &[], Some(&serde_json::json!("text"))).is_err());
        assert!(FetchRequest::build(Some("POST"), &[], Some(&serde_json::json!([1]))).is_err());
        assert!(FetchRequest::build(Some("GET"), &[h("bad name", "v")], None).is_err());
        assert!(FetchRequest::build(Some("GET"), &[h("x-a", "a\r\nb")], None).is_err());
        assert!(FetchRequest::build(Some("GET"), &[h("X-A", "1"), h("x-a", "2")], None).is_err());
        let big = serde_json::json!({"s": "x".repeat(MAX_REQUEST_BODY_BYTES)});
        assert!(FetchRequest::build(Some("POST"), &[], Some(&big)).is_err());
        // null body는 본문 없음으로 처리한다.
        assert!(
            FetchRequest::build(Some("POST"), &[], Some(&serde_json::Value::Null))
                .unwrap()
                .body
                .is_none()
        );
    }

    #[test]
    fn wallet_headers_cannot_be_set() {
        for name in [
            "PAYMENT-SIGNATURE",
            "X-Payment",
            "host",
            "Content-Length",
            "Transfer-Encoding",
            "Accept-Encoding",
        ] {
            assert!(
                FetchRequest::build(Some("GET"), &[h(name, "v")], None).is_err(),
                "{name} 를 받았다"
            );
        }
    }

    fn with_dir<T>(f: impl FnOnce(&Path) -> T) -> T {
        // 테스트 공용 임시 폴더를 지정하되 파일명은 타임스탬프·순번으로 분리한다.
        let dir = std::env::temp_dir().join(format!("kura-fetch-test-{}", std::process::id()));
        std::env::set_var("KURA_DOWNLOAD_DIR", &dir);
        f(&dir)
    }

    /// 저장 지연 시 쓰기 중인 경로를 `saving_file`과 안내 문구에 포함한다.
    #[test]
    fn late_save_reports_the_path_being_written() {
        with_dir(|dir| {
            let path = dir.join("kura-1-000001.png");
            let b = late_save_body("image/png".into(), 42, Some(path.clone()));
            let shown = path.display().to_string();
            assert_eq!(b.saving_file, shown);
            assert!(b.saved_file.is_empty() && b.image.is_none());
            assert!(b.text.contains(&shown), "{}", b.text);
            assert_eq!((b.bytes, b.content_type.as_str()), (42, "image/png"));
            // 단일 지정 폴더이므로 대체 폴더 안내가 포함되지 않는다.
            assert!(!b.text.contains("거절하면") && !b.text.contains("denied"));
        });
        let b = late_save_body("image/png".into(), 42, None);
        assert!(b.saving_file.is_empty() && b.saved_file.is_empty());
    }

    #[test]
    fn json_stays_text() {
        let b = classify("application/json".into(), br#"{"ok":true}"#.to_vec(), false);
        assert_eq!(b.text, r#"{"ok":true}"#);
        assert!(b.saved_file.is_empty() && b.image.is_none());
    }

    #[test]
    fn image_is_saved_and_inlined() {
        with_dir(|dir| {
            let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
            let b = classify("image/png".into(), png.clone(), false);
            assert!(b.saved_file.ends_with(".png"), "{b:?}");
            assert!(Path::new(&b.saved_file).starts_with(dir));
            assert_eq!(std::fs::read(&b.saved_file).unwrap(), png);
            assert_eq!(b.image.as_ref().unwrap().mime, "image/png");
            assert!(b.text.contains(&b.saved_file));
        });
    }

    #[test]
    fn other_binary_is_saved_not_inlined() {
        with_dir(|_| {
            let b = classify("application/pdf".into(), b"%PDF-1.7".to_vec(), false);
            assert!(b.saved_file.ends_with(".pdf"));
            assert!(b.image.is_none());
            // Content-Type이 없는 바이너리는 .bin 확장자를 사용한다.
            let b = classify(String::new(), vec![0xff, 0xfe, 0x00], false);
            assert!(b.saved_file.ends_with(".bin"));
        });
    }

    #[test]
    fn truncated_binary_is_not_saved() {
        let b = classify("image/png".into(), vec![1, 2, 3], true);
        assert!(b.saved_file.is_empty() && b.image.is_none());
        // 상한 초과 바이너리는 incomplete로 표시한다.
        assert!(b.incomplete);
    }

    #[test]
    fn truncated_text_is_incomplete_but_long_text_is_not() {
        with_dir(|_| {
            assert!(classify("text/plain".into(), b"abc".to_vec(), true).incomplete);
            let long = "가".repeat(MAX_BODY_CHARS + 10);
            assert!(!classify("text/plain".into(), long.into_bytes(), false).incomplete);
        });
    }

    #[test]
    fn long_text_keeps_full_copy() {
        with_dir(|_| {
            let long = "가".repeat(MAX_BODY_CHARS + 10);
            let b = classify("text/plain".into(), long.clone().into_bytes(), false);
            assert!(!b.saved_file.is_empty());
            assert_eq!(std::fs::read_to_string(&b.saved_file).unwrap(), long);
            assert!(b.text.chars().count() < long.chars().count() + 200);
        });
    }

    #[test]
    fn mime_parsing() {
        assert_eq!(mime_of("Image/PNG; charset=binary"), "image/png");
        assert_eq!(extension_for("application/vnd.api+json"), "json");
        assert_eq!(extension_for("application/x-whatever"), "bin");
    }
}
