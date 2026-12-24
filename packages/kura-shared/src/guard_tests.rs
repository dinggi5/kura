use super::*;
use std::path::PathBuf;

#[test]
fn normalize_evm_address_handles_case_whitespace_and_rejects_zero() {
    assert_eq!(
        normalize_evm_address("  0xAbCdEF0123456789aBcDeF0123456789AbCdEf01 ").unwrap(),
        "0xabcdef0123456789abcdef0123456789abcdef01"
    );
    assert!(normalize_evm_address("0x0000000000000000000000000000000000000000").is_err());
    assert!(normalize_evm_address("0x1234").is_err());
    assert!(!is_valid_evm_address("not-an-address"));
}

#[test]
fn normalize_origin_and_target_parts_match_canonical_rules() {
    let origin = normalize_origin_parts("HTTPS", "Pay.Example.", Some(443), false).unwrap();
    assert_eq!(origin, "https://pay.example");
    assert_eq!(
        normalize_target_parts(&origin, "/report///"),
        "https://pay.example/report"
    );
    assert_eq!(normalize_target_parts(&origin, "/"), "https://pay.example");
    assert_eq!(
        normalize_origin_parts("http", "localhost", Some(80), false).unwrap(),
        "http://localhost"
    );
    assert_eq!(
        normalize_origin_parts("https", "pay.example", Some(8443), false).unwrap(),
        "https://pay.example:8443"
    );
    assert_eq!(
        normalize_origin_parts("http", "::1", Some(8080), false).unwrap(),
        "http://[::1]:8080"
    );
    assert!(normalize_origin_parts("https", "pay.example", None, true).is_err());
    assert!(normalize_origin_parts("ftp", "pay.example", None, false).is_err());
}

#[test]
fn normalize_origin_parts_rejects_wildcards_and_malformed_hosts() {
    for host in [
        "*.example.com",
        "pay*.example",
        "a\\b.example",
        "a,b.example",
        "a..example",
        ".example",
        "pаy.example", // 키릴 а
        "例え.jp",
        "a_b.example",
        "[::1",
        "[g::1]",
        "[::::]",
        "[:]",
        "[::1].",
        "api.example..",
        "fe80::1%en0",
    ] {
        assert!(
            normalize_origin_parts("https", host, None, false).is_err(),
            "{host} must be rejected"
        );
    }
    assert_eq!(
        normalize_origin_parts("https", "xn--80ak6aa92e.com", None, false).unwrap(),
        "https://xn--80ak6aa92e.com"
    );
    assert_eq!(
        normalize_origin_parts("http", "[::1]", Some(8080), false).unwrap(),
        "http://[::1]:8080"
    );
    assert_eq!(
        normalize_origin_parts("https", "[2001:0db8::1]", None, false).unwrap(),
        "https://[2001:db8::1]"
    );
    assert_eq!(
        normalize_origin_parts("https", "127.0.0.1", None, false).unwrap(),
        "https://127.0.0.1"
    );
    assert!(normalize_seller("https://*.example.com").is_err());
    assert!(normalize_seller("https://::1").is_err());
    assert!(normalize_seller("https://[::::]").is_err());
    assert!(normalize_seller("https://api.example.com..").is_err());
    assert_eq!(
        normalize_seller("https://[2001:0db8::1]:443/").unwrap(),
        "https://[2001:db8::1]"
    );
    assert_eq!(
        normalize_seller("https://[::ffff:7f00:1]/").unwrap(),
        "https://[::ffff:127.0.0.1]"
    );
}

#[test]
fn idn_detection_and_trusted_seller_normalization() {
    assert!(host_is_idn_or_punycode("xn--80ak6aa92e.com"));
    assert!(host_is_idn_or_punycode("pay.XN--p1ai:8443"));
    assert!(host_is_idn_or_punycode("例え.jp"));
    assert!(!host_is_idn_or_punycode("pay.example:443"));
    assert!(!host_is_idn_or_punycode("[::1]:80"));
    assert!(origin_is_idn("https://xn--80ak6aa92e.com"));
    assert!(!origin_is_idn("https://api.example"));

    let pay = "0xAbCdEF0123456789aBcDeF0123456789AbCdEf01";
    let s = TrustedSeller::normalize("HTTPS://API.Example:443/", pay).unwrap();
    assert_eq!(s.origin, "https://api.example");
    assert_eq!(s.pay_to, pay.to_ascii_lowercase());
    assert!(TrustedSeller::normalize("https://xn--80ak6aa92e.com", pay).is_err());
    assert!(TrustedSeller::normalize(pay, pay).is_err());
    assert!(TrustedSeller::normalize("https://api.example/path", pay).is_err());
    assert!(TrustedSeller::normalize("https://api.example", "0x1234").is_err());
    assert!(TrustedSeller::normalize("https://*.example", pay).is_err());

    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(
        json,
        format!(
            "{{\"origin\":\"https://api.example\",\"pay_to\":\"{}\"}}",
            pay.to_ascii_lowercase()
        )
    );
    assert!(serde_json::from_str::<TrustedSeller>(
        "{\"origin\":\"https://a.example\",\"pay_to\":\"0x1\",\"x\":1}"
    )
    .is_err());
}

#[test]
fn history_auto_flag_is_backward_compatible() {
    let legacy: HistoryEntry =
        serde_json::from_str(r#"{"ts":1,"token":"USDC","to":"0x","amount":"1","status":"signed","detail":"n"}"#)
            .unwrap();
    assert!(!legacy.auto);
    assert!(!serde_json::to_string(&legacy).unwrap().contains("\"auto\""));
    let auto = HistoryEntry {
        auto: true,
        ..legacy
    };
    let json = serde_json::to_string(&auto).unwrap();
    assert!(json.ends_with(",\"auto\":true}"));
    assert!(serde_json::from_str::<HistoryEntry>(&json).unwrap().auto);
}

#[test]
fn taint_evidence_distinguishes_clean_missing_and_invalid() {
    let clean = TaintEvidence::clean();
    assert!(clean.is_clear());
    let json = serde_json::to_string(&clean).unwrap();
    assert!(json.contains("\"tainted_from\":\"\""));
    let back: TaintEvidence = serde_json::from_str(&json).unwrap();
    assert_eq!(back, clean);

    let legacy: TaintEvidence = serde_json::from_str("{}").unwrap();
    assert!(!legacy.is_clear());
    assert!(!legacy.taint_checked);
    assert_eq!(legacy.tainted_from, None);

    let missing_from = TaintEvidence {
        taint_checked: true,
        tainted_from: None,
    };
    assert!(!missing_from.is_clear());

    assert_eq!(
        parse_tainted_from("redirect:https://a.example"),
        Ok(Some(("https://a.example".into(), TaintReason::Redirect)))
    );
    assert_eq!(
        parse_tainted_from("partial:store"),
        Ok(Some((String::new(), TaintReason::Store)))
    );
    assert!(parse_tainted_from("https://a.example/path").is_err());
    assert!(parse_tainted_from("https://a.example\u{202E}").is_err());
}

#[test]
fn prune_taint_store_handles_ttl_eviction_and_future_clock() {
    let mut store = TaintStoreFile::default();
    for i in 0..18 {
        store.entries.push(ResponseTaint {
            source_origin: format!("https://s{i}.example"),
            at_secs: 1000 + i as u64,
            cross_origins: vec![],
            addresses: vec![],
            from_redirect: false,
            partial: false,
        });
    }
    // 900초 초과 만료 항목 1개 추가
    store.entries.push(ResponseTaint {
        source_origin: "https://old.example".into(),
        at_secs: 50,
        cross_origins: vec![],
        addresses: vec![],
        from_redirect: false,
        partial: false,
    });
    prune_taint_store(&mut store, 1100);
    assert_eq!(store.entries.len(), TAINT_MAX_ENTRIES);
    // 유효 항목 2건이 상한 때문에 밀려났으므로 store_degraded_at이 설정돼야 한다.
    assert!(store.store_degraded_at.is_some());
    // 901초 뒤에는 만료되어 정리된다.
    prune_taint_store(&mut store, 1100 + TAINT_TTL_SECS + 100);
    assert!(store.entries.is_empty());
    assert_eq!(store.store_degraded_at, None);

    // 60초 초과 미래 항목은 폐기 + 장애 표식 설정
    store.entries.push(ResponseTaint {
        source_origin: "https://future.example".into(),
        at_secs: 5000,
        cross_origins: vec![],
        addresses: vec![],
        from_redirect: false,
        partial: false,
    });
    prune_taint_store(&mut store, 4000);
    assert!(store.entries.is_empty());
    assert_eq!(store.store_degraded_at, Some(4000));
}

#[test]
fn taint_store_paths_and_strict_history_ownership() {
    let base = PathBuf::from("/tmp/kura");
    assert!(taint_store_paths(&base, "unattributed").is_some());
    assert!(taint_store_paths(&base, &"a".repeat(64)).is_some());
    assert!(taint_store_paths(&base, "../escape").is_none());

    let mut e = HistoryEntry {
        ts: 100,
        token: "USDC".into(),
        to: "0x1111111111111111111111111111111111111111".into(),
        amount: "1".into(),
        status: "signed".into(),
        detail: "0x01".into(),
        ..Default::default()
    };
    assert!(!history_strictly_owned_by(&e, "0xaaa", "0xbbb"));
    e.from = "0xAAA".into();
    e.spend_owner = Some("0xBBB".into());
    assert!(history_strictly_owned_by(&e, "0xaaa", "0xbbb"));
    assert!(!history_strictly_owned_by(&e, "", "0xbbb"));
    assert!(!history_strictly_owned_by(&e, "0xaaa", ""));
    assert!(is_active_payment_status("settle_failed"));
    assert!(!is_active_payment_status("expired"));
}

#[test]
fn taint_store_dedups_identical_entries_without_false_degradation() {
    let mut store = TaintStoreFile::default();
    for i in 0..25 {
        store.entries.push(ResponseTaint {
            source_origin: "https://same.example".into(),
            at_secs: 2000 + i as u64,
            cross_origins: vec!["https://other.example".into()],
            addresses: vec![],
            from_redirect: false,
            partial: false,
        });
    }
    prune_taint_store(&mut store, 2030);
    assert_eq!(store.entries.len(), 1);
    assert_eq!(store.entries[0].at_secs, 2024);
    assert_eq!(store.store_degraded_at, None);
}

#[test]
fn wallet_accounts_sign_message_is_order_independent() {
    let owner = WalletOwner::parse("0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266").unwrap();
    let wid = [7u8; 16];
    let a = wallet_accounts_sign_message(&owner, &wid, &[(1, [2u8; 20]), (0, owner.as_bytes20())]);
    let b = wallet_accounts_sign_message(&owner, &wid, &[(0, owner.as_bytes20()), (1, [2u8; 20])]);
    assert_eq!(a, b);
    assert!(a.starts_with(b"Kura/wallet-accounts/v1\0"));
}
