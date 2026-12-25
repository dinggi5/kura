// 사용자 추가 x402 서비스 URL 경계 검증·중복 차단·저장소 로딩 단위 테스트.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::custom_services::{
    all_services_in, append_custom_service, custom_services_path, read_custom_services_in,
    validate_public_https_url, CustomServiceInput, CUSTOM_SERVICES_MAX_BYTES, MAX_CUSTOM_SERVICES,
};
use crate::{BASE_MAINNET_ID, BASE_SEPOLIA_ID};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kura-custom-svc-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_input(url: &str) -> CustomServiceInput {
    CustomServiceInput {
        name: "My Price Feed".into(),
        url: url.into(),
        category: "data".into(),
        chain_id: BASE_MAINNET_ID,
        approx_usdc: "0.0050".into(),
        summary: "Real-time token quote endpoint".into(),
        docs_url: "https://docs.example.com/x402".into(),
    }
}

#[test]
fn validates_and_normalizes_public_https_urls() {
    let (origin, url) =
        validate_public_https_url("  HTTPS://API.Example.COM:443/v1/Search?q=Base ").unwrap();
    assert_eq!(origin, "https://api.example.com");
    assert_eq!(url, "https://api.example.com/v1/Search?q=Base");

    let (origin2, url2) = validate_public_https_url("https://api.example.com:8443/pay").unwrap();
    assert_eq!(origin2, "https://api.example.com:8443");
    assert_eq!(url2, "https://api.example.com:8443/pay");
}

#[test]
fn rejects_non_https_private_local_userinfo_and_fragment_urls() {
    for bad in [
        "",
        "http://api.example.com/v1",
        "javascript:alert(1)",
        "https://user:pass@api.example.com/v1",
        "https://api.example.com/v1#frag",
        "https://localhost/v1",
        "https://foo.localhost/v1",
        "https://printer.local/v1",
        "https://svc.internal/v1",
        "https://intranet/v1",
        "https://127.0.0.1/v1",
        "https://127.1/v1",
        "https://0x7f.0.0.1/v1",
        "https://0x7f.0x1/v1",
        "https://10.0.0.5/v1",
        "https://172.16.0.1/v1",
        "https://192.168.1.10/v1",
        "https://169.254.169.254/latest",
        "https://100.64.0.1/v1",
        "https://[::1]/v1",
        "https://[fe80::1]/v1",
        "https://[fc00::1]/v1",
        "https://[::ffff:127.0.0.1]/v1",
        "https://api.example.com/v1\nHeader: x",
    ] {
        assert!(
            validate_public_https_url(bad).is_err(),
            "차단해야 할 URL이 통과함: {bad}"
        );
    }
}

#[test]
fn append_generates_slug_normalizes_cost_and_blocks_duplicates() {
    let mut list = Vec::new();
    let rec = append_custom_service(&mut list, sample_input("https://api.example.com/v1/quote"))
        .unwrap();
    assert_eq!(rec.id, "custom-my-price-feed");
    assert_eq!(rec.origin, "https://api.example.com");
    assert_eq!(rec.approx_usdc, "0.005");

    // 같은 체인의 중복 URL(끝 슬래시 차이 포함)은 거부한다.
    let dup = append_custom_service(&mut list, sample_input("https://api.example.com/v1/quote/"));
    assert!(dup.is_err());

    // 내장 카탈로그와 동일한 체인·URL도 거부한다.
    let builtin_dup = append_custom_service(&mut list, sample_input("https://api.exa.ai/search"));
    assert!(builtin_dup.is_err());

    // 같은 이름이지만 다른 URL이면 -2 접미사로 고유 ID를 부여한다.
    let second =
        append_custom_service(&mut list, sample_input("https://api.example.com/v2/quote")).unwrap();
    assert_eq!(second.id, "custom-my-price-feed-2");

    // 선택 필드(비용·설명·문서)를 비워도 정상 등록된다.
    let minimal = append_custom_service(
        &mut list,
        CustomServiceInput {
            name: "테스트 서비스".into(),
            url: "https://testnet.example.org/x402".into(),
            category: "search".into(),
            chain_id: BASE_SEPOLIA_ID,
            approx_usdc: "".into(),
            summary: "".into(),
            docs_url: "".into(),
        },
    )
    .unwrap();
    assert_eq!(minimal.id, "custom-testnet-example-org");
    assert_eq!(minimal.approx_usdc, "");
    assert!(minimal.to_service_entry().custom);
    assert_eq!(minimal.to_service_entry().network, "base-sepolia");
}

#[test]
fn append_rejects_bad_cost_and_enforces_cap() {
    let mut list = Vec::new();
    for bad_cost in ["0", "0.00", "-1", "abc", "1.1234567", "1000000"] {
        let mut inp = sample_input("https://api.example.com/v1");
        inp.approx_usdc = bad_cost.into();
        assert!(
            append_custom_service(&mut list, inp).is_err(),
            "차단해야 할 금액: {bad_cost}"
        );
    }

    for i in 0..MAX_CUSTOM_SERVICES {
        let mut inp = sample_input(&format!("https://api.example.com/v{i}"));
        inp.name = format!("Svc {i}");
        append_custom_service(&mut list, inp).unwrap();
    }
    let overflow = append_custom_service(&mut list, sample_input("https://api.example.com/extra"));
    assert!(overflow.is_err());
}

#[test]
fn reads_merges_and_fails_closed_on_corrupt_or_oversized_file() {
    let dir = temp_dir("io");
    // 파일이 없으면 내장 6종만 오류 없이 반환한다.
    let (initial, err) = all_services_in(&dir);
    assert!(err.is_none());
    assert_eq!(initial.len(), 6);
    assert!(initial.iter().all(|e| !e.custom));

    // 정상 JSON 기록 후 병합 조회(직접 입력 분류 포함).
    let mut list = Vec::new();
    let mut custom_inp = sample_input("https://api.example.com/v1/feed");
    custom_inp.category = "  금융  ".into();
    let created = append_custom_service(&mut list, custom_inp).unwrap();
    assert_eq!(created.category, "금융");
    let path = custom_services_path(&dir);
    fs::write(&path, serde_json::to_vec_pretty(&list).unwrap()).unwrap();
    let (merged, err) = all_services_in(&dir);
    assert!(err.is_none());
    assert_eq!(merged.len(), 7);
    assert!(merged.last().unwrap().custom);
    let filtered = crate::filter_service_entries(&merged, Some("금융"), Some(BASE_MAINNET_ID)).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, created.id);

    // 빈 분류·길이 초과·제어문자는 차단한다.
    for bad_cat in ["", "   ", &"a".repeat(25), "fin\nance"] {
        let mut bad = sample_input("https://api.example.com/v1/badcat");
        bad.category = bad_cat.into();
        assert!(append_custom_service(&mut Vec::new(), bad).is_err());
    }

    // 손상된 JSON이면 내장 목록은 유지하되 오류를 반환한다.
    fs::write(&path, b"{broken").unwrap();
    assert!(read_custom_services_in(&dir).is_err());
    let (fallback, err) = all_services_in(&dir);
    assert!(err.is_some());
    assert_eq!(fallback.len(), 6);

    // 파일 크기 상한 초과도 차단한다.
    fs::write(&path, vec![b' '; CUSTOM_SERVICES_MAX_BYTES + 1]).unwrap();
    assert!(read_custom_services_in(&dir).is_err());

    let _ = fs::remove_dir_all(&dir);
}
