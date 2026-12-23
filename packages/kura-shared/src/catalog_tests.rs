// 정적 x402 카탈로그 무결성과 필터 규칙 단위 테스트.

use std::collections::HashSet;

use crate::{
    catalog_services, filter_catalog_services, has_unsafe_control_chars, normalize_seller,
    ServiceEntry, BASE_MAINNET_ID, BASE_SEPOLIA_ID, CATALOG_CATEGORIES, CATALOG_VERIFIED_AT,
};

#[test]
fn catalog_entries_satisfy_schema_and_seller_invariants() {
    let entries = catalog_services();
    assert_eq!(entries.len(), 7);
    assert_eq!(CATALOG_VERIFIED_AT, "2026-12-23");

    let mut ids = HashSet::new();
    let mut seen_categories = HashSet::new();

    for entry in entries {
        assert!(!entry.id.is_empty());
        assert!(ids.insert(entry.id.as_ref()), "중복 id: {}", entry.id);
        assert!(
            CATALOG_CATEGORIES.contains(&entry.category.as_ref()),
            "미정의 카테고리: {} ({})",
            entry.category,
            entry.id
        );
        seen_categories.insert(entry.category.as_ref());

        match entry.chain_id {
            BASE_MAINNET_ID => assert_eq!(entry.network, "base", "{}", entry.id),
            BASE_SEPOLIA_ID => assert_eq!(entry.network, "base-sepolia", "{}", entry.id),
            other => panic!("지원 외 chain_id {other} ({})", entry.id),
        }

        // 모든 origin은 위임장 판매자 정규화 규칙을 그대로 통과해야 한다.
        assert_eq!(
            normalize_seller(&entry.origin),
            Ok(entry.origin.to_string()),
            "origin이 정규화 형식과 다름: {}",
            entry.id
        );

        // URL은 반드시 자기 origin으로 시작하고 경로/쿼리 경계가 맞아야 한다.
        assert!(
            entry.url.starts_with(entry.origin.as_ref()),
            "url이 origin으로 시작하지 않음: {}",
            entry.id
        );
        let tail = &entry.url[entry.origin.len()..];
        assert!(
            tail.is_empty() || tail.starts_with('/') || tail.starts_with('?'),
            "origin 직후 경계가 잘못됨: {} ({})",
            entry.url,
            entry.id
        );

        assert!(
            matches!(entry.method.as_ref(), "GET" | "POST"),
            "예상 외 method: {} ({})",
            entry.method,
            entry.id
        );

        if entry.method == "GET" {
            assert!(
                entry.sample_body.is_none(),
                "GET 항목은 sample_body가 없어야 함: {}",
                entry.id
            );
        }

        if let Some(raw) = entry.sample_body.as_deref() {
            let parsed: serde_json::Value = serde_json::from_str(raw)
                .unwrap_or_else(|e| panic!("sample_body JSON 파싱 실패 ({}): {e}", entry.id));
            assert!(
                parsed.is_object(),
                "sample_body는 JSON 객체여야 함: {}",
                entry.id
            );
            assert_eq!(entry.sample_body_json(), Some(parsed));
        } else {
            assert!(entry.sample_body_json().is_none());
        }

        for text in [
            entry.name.as_ref(),
            entry.approx_usdc.as_ref(),
            entry.docs_url.as_ref(),
            entry.summary_ko.as_ref(),
            entry.summary_en.as_ref(),
            entry.note_ko.as_ref(),
            entry.note_en.as_ref(),
        ] {
            assert!(!text.trim().is_empty(), "빈 필드 ({})", entry.id);
            assert!(!has_unsafe_control_chars(text), "제어문자 포함 ({})", entry.id);
        }
        assert!(entry.docs_url.starts_with("https://"), "{}", entry.id);
        let price: f64 = entry.approx_usdc.parse().expect("approx_usdc는 숫자여야 함");
        assert!(price > 0.0, "{}", entry.id);
    }

    assert_eq!(seen_categories.len(), CATALOG_CATEGORIES.len());
}

#[test]
fn filter_catalog_services_normalizes_category_and_filters_chain() {
    let all = filter_catalog_services(None, None).unwrap();
    assert_eq!(all.len(), 7);

    let blank = filter_catalog_services(Some("   "), None).unwrap();
    assert_eq!(blank.len(), 7);

    let mainnet = filter_catalog_services(None, Some(BASE_MAINNET_ID)).unwrap();
    assert_eq!(mainnet.len(), 6);
    assert!(mainnet.iter().all(|e| e.chain_id == BASE_MAINNET_ID));

    let sepolia = filter_catalog_services(None, Some(BASE_SEPOLIA_ID)).unwrap();
    assert_eq!(sepolia.len(), 1);
    assert_eq!(sepolia[0].id, "weatherxm-testnet");

    let search = filter_catalog_services(Some("  SEARCH "), Some(BASE_MAINNET_ID)).unwrap();
    assert_eq!(search.len(), 1);
    assert_eq!(search[0].id, "exa-search");

    let none_on_mainnet = filter_catalog_services(Some("test"), Some(BASE_MAINNET_ID)).unwrap();
    assert!(none_on_mainnet.is_empty());

    let err = filter_catalog_services(Some("video"), None).unwrap_err();
    assert!(err.contains("video") && err.contains("search"));
}

#[test]
fn service_entry_json_roundtrip_preserves_fields() {
    for entry in catalog_services() {
        let json = serde_json::to_string(entry).unwrap();
        let back: ServiceEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, entry);
    }
}
