// x402_fetch 요청 검증·응답 분류·파일 저장 단위 테스트.

use std::path::Path;

use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::Method;

use super::response::late_save_body;
use super::storage::extension_for;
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

#[test]
fn ascii_compatible_charsets_count_as_readable() {
    use super::storage::foreign_charset;
    for ct in [
        "text/plain",
        "text/plain; charset=utf-8",
        "application/json; Charset=\"UTF-8\"",
        "text/html; charset=us-ascii",
        "text/html; charset=EUC-KR",
        "text/plain; charset=shift_jis",
        "text/plain; charset=iso-8859-1",
        "text/plain; charset=windows-1252",
    ] {
        assert!(!foreign_charset(ct), "{ct}");
    }
    for ct in [
        "text/plain; charset=utf-16",
        "text/html; charset=\"UTF-16LE\"",
        "text/plain; charset=iso-2022-jp",
        "application/json; q=1; charset=utf-7",
    ] {
        assert!(foreign_charset(ct), "{ct}");
    }
}
