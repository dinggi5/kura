// 응답 MIME 판별과 다운로드 파일 안전 저장(0600 생성·중복 방지·macOS 격리 속성).

use std::path::{Path, PathBuf};

use crate::ts;

/// `Content-Type` 헤더에서 파라미터를 제외한 소문자 MIME을 추출한다.
pub fn mime_of(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// ASCII와 호환되지 않는 문자 집합을 선언했는지. 그런 본문은 바이트 그대로 훑으면 주소를 놓칠 수 있다.
/// ASCII 상위 호환 집합(euc-kr · shift_jis · iso-8859-* 등)은 주소가 같은 바이트로 남으므로 제외한다.
pub(super) fn foreign_charset(content_type: &str) -> bool {
    content_type.split(';').skip(1).any(|param| {
        let Some((key, value)) = param.split_once('=') else {
            return false;
        };
        let value = value.trim().trim_matches('"').to_ascii_lowercase();
        key.trim().eq_ignore_ascii_case("charset")
            && (["utf-7", "utf-16", "utf-32", "ucs-", "iso-2022-", "ebcdic"]
                .iter()
                .any(|p| value.starts_with(p))
                || matches!(
                    value.as_str(),
                    "unicode"
                        | "unicodefffe"
                        | "unicodefeff"
                        | "csunicode"
                        | "iso-10646-ucs-2"
                        | "csiso2022kr"
                        | "hz-gb-2312"
                        | "ibm037"
                        | "ibm500"
                        | "ibm1026"
                        | "cp037"
                        | "cp500"
                        | "cp875"
                        | "cp1026"
                ))
    })
}

/// 텍스트 본문으로 반환할 MIME인지 판별한다.
pub(super) fn is_textual(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime == "application/json"
        || mime.ends_with("+json")
        || mime == "application/xml"
        || mime.ends_with("+xml")
        || mime == "application/javascript"
        || mime == "application/x-ndjson"
        || mime == "application/x-www-form-urlencoded"
}

/// MIME이 없으면 UTF-8 유효성으로 판별한다.
pub(super) fn textual_bytes(mime: &str, bytes: &[u8]) -> bool {
    if mime.is_empty() {
        std::str::from_utf8(bytes).is_ok()
    } else {
        is_textual(mime)
    }
}

/// MCP image content로 첨부할 수 있는 이미지 MIME인지 판별한다.
pub(super) fn inline_image_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// MIME 기반 저장 파일 확장자(경로 조작 방지를 위해 서버 파일명은 사용하지 않음).
pub(super) fn extension_for(mime: &str) -> &'static str {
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

/// 저장 폴더 후보 목록(`KURA_DOWNLOAD_DIR` > `~/Downloads/Kura` > `~/.kura/downloads`).
pub(super) fn download_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Some(d) = std::env::var_os("KURA_DOWNLOAD_DIR").filter(|v| !v.is_empty()) {
        // 환경변수가 지정되면 폴백 없이 해당 폴더만 사용한다.
        dirs_out.push(PathBuf::from(d));
        return dirs_out;
    }
    if let Some(d) = dirs::download_dir() {
        dirs_out.push(d.join("Kura"));
    }
    if let Ok(j) = crate::wallet::data_dir() {
        dirs_out.push(j.join("downloads"));
    }
    dirs_out
}

/// 저장 지연 시 현재 쓰기 대상 경로를 전달하기 위한 공유 슬롯.
pub(super) type Trying = std::sync::Arc<std::sync::Mutex<Option<PathBuf>>>;

/// 새 파일에 바이트를 저장한다(덮어쓰기 금지, 실패 시 다음 후보 폴더 시도).
/// `trying`이 있으면 쓰기 전에 대상 경로를 기록해 권한 대기 타임아웃 시 안내한다.
pub(super) fn save_bytes(
    bytes: &[u8],
    ext: &str,
    trying: Option<&Trying>,
) -> Result<PathBuf, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let mut last_err = ts!("저장할 폴더가 없습니다", "No folder to save into").to_string();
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
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(WriteErr::Other(e.to_string()));
    }
    drop(f);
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
