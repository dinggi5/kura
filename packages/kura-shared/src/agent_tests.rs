use crate::*;
use std::collections::BTreeMap;

fn fields<'a>(taint: &'a TaintEvidence, project: &'a str) -> RequestFields<'a> {
    RequestFields {
        id: "abc",
        created: 7,
        kind: KIND_X402,
        token: "USDC",
        to: "0x1111111111111111111111111111111111111111",
        amount: "0.01",
        memo: "m",
        resource: "https://api.example.com/x",
        chain_id: BASE_SEPOLIA_ID,
        account: 0,
        from: "0x2222222222222222222222222222222222222222",
        project,
        taint,
        headless_auto_only: false,
    }
}

#[test]
fn request_message_binds_every_field() {
    let clean = TaintEvidence::clean();
    let base = request_message(&fields(&clean, ""));
    assert!(base.starts_with(b"Kura/agent-request/v1\0"));
    assert_eq!(base, request_message(&fields(&clean, "")));
    assert_ne!(base, request_message(&fields(&clean, "p")));
    let unchecked = TaintEvidence::default();
    assert_ne!(base, request_message(&fields(&unchecked, "")));
    let tainted = TaintEvidence {
        taint_checked: true,
        tainted_from: Some("https://evil.example".into()),
    };
    assert_ne!(base, request_message(&fields(&tainted, "")));
    // 길이 접두로 필드 경계를 옮겨 같은 바이트를 만들 수 없다.
    let mut a = fields(&clean, "");
    a.memo = "ab";
    a.resource = "c";
    let mut b = fields(&clean, "");
    b.memo = "a";
    b.resource = "bc";
    assert_ne!(request_message(&a), request_message(&b));
}

#[test]
fn agents_preimage_keeps_legacy_seal_and_separates_empty_registry() {
    assert!(agents_hash_preimage(None).is_empty());
    let empty = BTreeMap::new();
    assert_eq!(agents_hash_preimage(Some(&empty)), b"\x01{}".to_vec());
    let mut one = BTreeMap::new();
    one.insert(
        "codex".to_string(),
        RegisteredAgent {
            address: "0x3333333333333333333333333333333333333333".into(),
            registered_at: 1,
            mandate_heads: BTreeMap::new(),
        },
    );
    let bytes = agents_hash_preimage(Some(&one));
    assert_eq!(bytes[0], 0x01);
    assert_ne!(bytes, agents_hash_preimage(Some(&empty)));
}

#[test]
fn seller_normalization() {
    assert_eq!(
        normalize_seller("HTTPS://API.Example.com/").unwrap(),
        "https://api.example.com"
    );
    assert_eq!(
        normalize_seller("https://api.example.com:443").unwrap(),
        "https://api.example.com"
    );
    assert_eq!(
        normalize_seller("http://localhost:8080").unwrap(),
        "http://localhost:8080"
    );
    assert!(normalize_seller("https://api.example.com/path").is_err());
    assert!(normalize_seller("https://u@api.example.com").is_err());
    assert!(normalize_seller("ftp://api.example.com").is_err());
    assert!(normalize_seller("0xZZ").is_err());
    assert_eq!(
        normalize_seller("0xABCDEFabcdefABCDEFabcdefABCDEFabcdefABCD").unwrap(),
        "0xabcdefabcdefabcdefabcdefabcdefabcdefabcd"
    );
}

#[test]
fn project_names() {
    assert!(project_ok("busan report"));
    assert!(!project_ok(""));
    assert!(!project_ok(" lead"));
    assert!(!project_ok("a\u{202E}b"));
    assert!(!project_ok(&"x".repeat(PROJECT_MAX_CHARS + 1)));
    assert!(agent_id_ok("claude-code") && !agent_id_ok("other"));
}

#[test]
fn official_and_custom_agent_id_rules() {
    assert_eq!(
        AGENT_IDS,
        [
            "antigravity",
            "claude-code",
            "codex",
            "claude-desktop",
            "cursor",
            "kura-worker"
        ]
    );
    for id in AGENT_IDS {
        assert!(is_official_agent_id(id), "{id}");
        assert!(!is_custom_agent_id(id), "{id}");
        assert!(agent_id_ok(id), "{id}");
    }
    let max_slug = format!("custom-{}", "a".repeat(32));
    for ok in [
        "custom-a",
        "custom-0",
        "custom-my-bot",
        "custom-a1-b2-c3",
        max_slug.as_str(),
    ] {
        assert!(!is_official_agent_id(ok), "{ok}");
        assert!(is_custom_agent_id(ok), "{ok}");
        assert!(agent_id_ok(ok), "{ok}");
    }
    let over_slug = format!("custom-{}", "a".repeat(33));
    for bad in [
        "",
        "other",
        "claude",
        "nobody",
        "custom",
        "custom-",
        "custom--a",
        "custom-a-",
        "custom-a--b",
        "custom-A",
        "custom-a b",
        "custom-a:b",
        "custom-a.b",
        "custom-a/b",
        "custom-봇",
        over_slug.as_str(),
    ] {
        assert!(!is_official_agent_id(bad), "{bad}");
        assert!(!is_custom_agent_id(bad), "{bad}");
        assert!(!agent_id_ok(bad), "{bad}");
    }
}

#[test]
fn seller_rate_counts_only_recent_paid_rows_of_that_origin() {
    let row = |ts: u64, origin: &str, status: &str| HistoryEntry {
        ts,
        origin: origin.into(),
        status: status.into(),
        ..Default::default()
    };
    let o = "https://api.example.com";
    let mut rows: Vec<_> = (0..SELLER_PER_MIN as u64 - 1)
        .map(|i| row(1000 + i, o, "signed"))
        .collect();
    rows.push(row(1000, o, "failed"));
    rows.push(row(1000, "https://other.example", "settled"));
    rows.push(row(900, o, "settled"));
    assert!(!seller_rate_exceeded(&rows, o, 1030));
    rows.push(row(1029, o, "unknown"));
    assert!(seller_rate_exceeded(&rows, o, 1030));
    assert!(!seller_rate_exceeded(&rows, o, 1200));
    assert_eq!(seller_payments_within(&rows, "", 1030), 0);
}

#[test]
fn worker_agent_is_official() {
    assert_eq!(AGENT_IDS.len(), 6);
    assert_eq!(&AGENT_IDS[..3], &["antigravity", "claude-code", "codex"]);
    assert_eq!(AGENT_IDS[5], WORKER_AGENT_ID);
    assert!(is_official_agent_id(WORKER_AGENT_ID));
    assert!(!is_custom_agent_id(WORKER_AGENT_ID));
    assert!(agent_id_ok(WORKER_AGENT_ID));
}

#[test]
fn headless_flag_is_appended_only_when_set() {
    let clean = TaintEvidence::clean();
    let legacy = request_message(&fields(&clean, "p"));
    let mut expected = b"Kura/agent-request/v1\0".to_vec();
    for part in [
        "abc",
        "7",
        KIND_X402,
        "USDC",
        "0x1111111111111111111111111111111111111111",
        "0.01",
        "m",
        "https://api.example.com/x",
        &BASE_SEPOLIA_ID.to_string(),
        "0",
        "0x2222222222222222222222222222222222222222",
        "p",
        "1",
        "+",
        "",
    ] {
        expected.extend_from_slice(&(part.len() as u32).to_be_bytes());
        expected.extend_from_slice(part.as_bytes());
    }
    assert_eq!(legacy, expected, "플래그가 꺼져 있으면 이전 판과 같은 바이트다");
    let mut f = fields(&clean, "p");
    f.headless_auto_only = true;
    let headless = request_message(&f);
    assert_ne!(headless, legacy);
    assert!(headless.starts_with(&legacy));
    assert!(headless.ends_with(b"headless_auto_only=1"));
}
