// HTTP 응답 스트리밍 읽기와 본문·파일·인라인 이미지 분류.
// 결제 후 응답 유실을 막기 위해 읽기·저장 오류를 예외로 삼키지 않고 플래그와 안내로 보고한다.

use std::path::PathBuf;

use reqwest::header::CONTENT_TYPE;

use crate::{taint, tf, ts};

use super::storage::{
    download_dirs, extension_for, inline_image_mime, mime_of, save_bytes, textual_bytes, Trying,
};

/// 응답 스트리밍 읽기 상한(바이트, 메모리 보호).
pub const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

/// 반환 텍스트 문자 수 상한(초과 시 전체 본문을 파일로 저장).
pub const MAX_BODY_CHARS: usize = 100_000;

/// MCP image content 첨부용 원본 이미지 크기 상한(바이트).
pub const MAX_INLINE_IMAGE_BYTES: usize = 3 * 1024 * 1024;

/// 파일 저장 대기 상한(macOS 폴더 접근 권한 대화상자 등으로 인한 무기한 블록 방지).
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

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

/// 응답 본문을 `cap` 바이트까지만 스트리밍으로 읽는다. 반환: (읽은 바이트, 상한 초과 여부).
pub async fn read_limited(resp: reqwest::Response, cap: usize) -> Result<(Vec<u8>, bool), String> {
    read_limited_for(resp, cap, taint::current_owner().as_deref()).await
}

pub(crate) async fn read_limited_for(
    resp: reqwest::Response,
    cap: usize,
    owner: Option<&str>,
) -> Result<(Vec<u8>, bool), String> {
    match read_tracked(resp, cap, owner).await? {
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
                    Some(tf!("본문을 읽지 못했습니다: {e}", "Couldn't read the body: {e}")),
                )
            }
        }
    }
}

// 본문을 표시용으로 자르거나 파일로 넘기기 전에 검사한다. 수신 실패 시에도 받은 부분은 보존한다.
async fn read_tracked(
    resp: reqwest::Response,
    cap: usize,
    owner: Option<&str>,
) -> Result<(Vec<u8>, bool, Option<String>), String> {
    let url = resp.url().clone();
    let mut headers = resp.headers().clone();
    if !super::redirect_status(resp.status().as_u16()) {
        headers.remove(reqwest::header::LOCATION);
    }
    let (bytes, truncated, err) = read_partial(resp, cap).await;
    super::record_received(owner, &url, &headers, &bytes, truncated || err.is_some())?;
    Ok((bytes, truncated, err))
}

/// 응답 본문을 읽어 `FetchedBody`로 분류한다.
/// 결제 후 호출되므로 읽기·저장 실패 시에도 `Err`를 내지 않고 본문·플래그로 보고한다.
pub async fn read_response(resp: reqwest::Response) -> FetchedBody {
    read_response_for(resp, taint::current_owner().as_deref())
        .await
        .unwrap_or_else(FetchedBody::text)
}

pub(crate) async fn read_response_for(
    resp: reqwest::Response,
    owner: Option<&str>,
) -> Result<FetchedBody, String> {
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(mime_of)
        .unwrap_or_default();
    let (bytes, truncated, read_err) = read_tracked(resp, MAX_RESPONSE_BYTES, owner).await?;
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
            "\n…(응답을 끝까지 받지 못했습니다: {e})",
            "\n…(the response didn't arrive in full: {e})"
        ));
    }
    Ok(body)
}

/// 저장이 `SAVE_WAIT`을 초과했을 때의 응답을 생성한다(백그라운드 저장은 계속 진행).
pub(super) fn late_save_body(
    content_type: String,
    len: usize,
    trying: Option<PathBuf>,
) -> FetchedBody {
    // 폴더 접근을 묻는 창은 macOS에만 있다.
    let ask = if cfg!(target_os = "macos") {
        ts!(
            " macOS 가 다운로드 폴더 접근을 묻고 있으면 허용하십시오.",
            " If macOS is asking for access to the Downloads folder, allow it."
        )
    } else {
        ""
    };
    let Some(path) = trying else {
        return FetchedBody {
            text: tf!(
                "({len} 바이트를 받았지만 파일 저장이 끝나지 않았습니다.{ask})",
                "(Received {len} bytes, but saving the file didn't finish.{ask})"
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
        "({len} 바이트를 받았습니다. 파일 저장이 아직 끝나지 않았습니다 — 끝나면 여기에 생깁니다: {shown}.{ask}",
        "(Received {len} bytes. Saving the file hasn't finished yet — when it does, it will be at: {shown}.{ask}"
    );
    if let Some(alt) = later.first() {
        text.push_str(&tf!(
            " 거절하면 여기에 저장합니다: {alt}",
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
    let textual = textual_bytes(&content_type, &bytes);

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
                    "\n…(응답이 {}MB를 넘어 거기까지만 받았습니다)",
                    "\n…(the response was over {} MB — only that much was read)",
                    MAX_RESPONSE_BYTES / (1024 * 1024)
                ));
            }
            match save_bytes(&bytes, extension_for(&content_type), trying) {
                Ok(p) => {
                    saved_file = p.display().to_string();
                    text.push_str(&tf!(
                        "\n…(본문이 길어 잘랐습니다 — 받은 전체는 파일에 있습니다: {saved_file})",
                        "\n…(body truncated — everything received is in this file: {saved_file})"
                    ));
                }
                Err(e) => {
                    save_failed = true;
                    text.push_str(&tf!(
                        "\n…(본문이 길어 잘랐습니다. 전체를 파일로 남기지 못했습니다: {e})",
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
                "({shown_type} 응답이 {}MB를 넘어 받지 못했습니다.)",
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
    let (text, saved_file, save_failed) =
        match save_bytes(&bytes, extension_for(&content_type), trying) {
            Ok(p) => {
                let path = p.display().to_string();
                (
                    tf!(
                        "({shown_type} · {len} 바이트 — 파일로 저장했습니다: {path})",
                        "({shown_type} · {len} bytes — saved to: {path})"
                    ),
                    path,
                    false,
                )
            }
            Err(e) => (
                tf!(
                    "({shown_type} · {len} 바이트 — 파일로 저장하지 못했습니다: {e})",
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
