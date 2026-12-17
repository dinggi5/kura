use super::*;
use crate::history::HistoryEntry;
use crate::ipc::review::{compute_send_review_id, verify_send_review};
use crate::policy::{self, WalletOwner};
use AddressSource::*;

fn addr(prefix: &str, body: &str, suffix: &str) -> String {
    format!(
        "0x{prefix}{}{suffix}",
        body.repeat(40 - prefix.len() - suffix.len())
    )
}

#[test]
fn edges_and_typos_are_hex_digits() {
    let base = addr("dead", "1", "beef");
    assert_eq!(similarity(&base, &base), None);
    assert_eq!(
        similarity(&base, &addr("dead", "2", "beef")),
        Some((4, 4, 32))
    );
    assert_eq!(similarity(&base, &addr("dea", "2", "beef")), None);
    assert_eq!(similarity(&base, &addr("dead", "2", "eef")), None);
    let flat = addr("", "1", "");
    assert_eq!(similarity(&flat, &addr("2", "1", "")), Some((0, 39, 1)));
    assert_eq!(similarity(&flat, &addr("2", "1", "2")), Some((0, 0, 2)));
    assert_eq!(similarity(&flat, &addr("22", "1", "2")), None);
    for (p, s, yes) in [
        ("0000", "beef", false),
        ("0000a", "beef", false),
        ("0000aa", "beef", true),
        ("dead", "0000", false),
        ("dead", "a0000", false),
        ("dead", "aa0000", true),
        ("000000", "000000", true),
        ("000000", "00000", false),
    ] {
        assert_eq!(
            similarity(&addr(p, "1", s), &addr(p, "2", s)).is_some(),
            yes
        );
    }
    let vanity = addr("0000a", "1", "a0000");
    assert_eq!(
        similarity(&vanity, &addr("0000b", "1", "b0000")),
        Some((4, 4, 2))
    );
}

#[test]
fn ranking_dedup_self_and_labels() {
    let to = addr("", "a", "");
    let mut c = Corpus::default();
    c.insert(&to, Trusted, "");
    c.insert(&addr("e", "a", ""), Send, "");
    c.insert(&addr("b", "a", ""), Send, "");
    c.insert(&addr("c", "a", ""), Payment, "");
    let own = addr("d", "a", "");
    c.insert(&own.to_uppercase(), Trusted, "");
    c.insert(&own, Account, &format!("\u{202e}a\n{}", "나".repeat(99)));
    c.insert(&own, Send, "");
    let m = ranked(&to, &c);
    assert_eq!(m.len(), 3);
    assert_eq!(m[0].source, Account);
    assert_eq!(m[0].label, format!("a{}", "나".repeat(79)));
    assert_eq!(m[1].source, Payment);
    assert_eq!(m[2].address, addr("b", "a", ""));
    let mut c = Corpus::default();
    c.insert(&own, Account, "");
    c.insert(&to, Account, "");
    assert!(ranked(&to, &c).is_empty());
}

#[test]
fn smaller_distance_then_longer_edges_beat_source_priority() {
    let mut c = Corpus::default();
    let to = addr("", "a", "");
    c.insert(&addr("b", "a", "b"), Account, "");
    c.insert(&addr("bb", "a", ""), Trusted, "");
    c.insert(&addr("c", "a", ""), Send, "");
    let hits = ranked(&to, &c);
    assert_eq!(
        hits.iter().map(|m| m.source).collect::<Vec<_>>(),
        [Send, Trusted, Account]
    );
}

#[test]
fn command_scopes_trust_and_requires_confirmation_on_corruption() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("similar-command");
    let root = addr("", "1", "");
    let own = addr("", "2", "");
    let to = addr("", "3", "");
    let trusted = addr("4", "3", "");
    let other = addr("5", "3", "");
    let write = |file: &str, data| crate::store::write_json(dir.0.join(file), &data).unwrap();
    write(
        "wallet.enc",
        serde_json::json!({"version":3,"salt":"","nonce":"","ciphertext":"",
        "address":root,"accounts":[{"index":1,"address":own}]}),
    );
    let scope = GuardScope::active().unwrap();
    let file = policy::chain_file_name(scope.chain_id, "trusted");
    write(
        &file,
        serde_json::json!({"v":2,"by_owner":{(root):[trusted], (own.clone()):[other]}}),
    );
    let check = |s: &str| check_similar_address(s.to_string(), scope.chain_id, 0);
    let result = check(&to.to_uppercase()).unwrap();
    assert!(!result.unreadable);
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].address, trusted);
    assert_eq!(result.matches[0].source, Trusted);
    assert!(check(&addr("", "0", "")).is_err());
    assert!(check("0x1234").is_err());
    assert!(check_similar_address(to.clone(), 1, 0).is_err());
    assert!(check_similar_address(to.clone(), scope.chain_id, 1).is_err());
    std::fs::write(dir.0.join(file), "{").unwrap();
    let broken = check(&own).unwrap();
    assert!(broken.matches.is_empty() && broken.unreadable);
    let id = compute_send_review_id(scope.chain_id, 0, "ETH", &own, "1", &broken);
    assert_ne!(id, broken.review_id);
    assert_ne!(
        id,
        compute_send_review_id(scope.chain_id, 0, "ETH", &own, "2", &broken)
    );
    assert!(verify_send_review(&id, &broken, Some(&id), None).is_err());
    assert!(verify_send_review(&id, &broken, Some(&id), Some(false)).is_err());
    assert!(verify_send_review(&id, &broken, Some(&id), Some(true)).is_ok());
    assert!(verify_send_review(&id, &broken, Some("stale"), Some(true)).is_err());
    assert!(verify_send_review(&id, &broken, None, None).is_err());
}

#[test]
fn limits_are_per_account_and_kind() {
    let _dir = crate::store::test_dir::use_temp("similar-cap");
    let root = WalletOwner::parse(&addr("", "1", "")).unwrap();
    let scope = GuardScope {
        chain_id: 8453,
        account: 0,
        sender: root.clone(),
        root_owner: root,
    };
    let row = |n, status: &str| HistoryEntry {
        status: status.into(),
        to: format!("0x{n:040x}"),
        origin: "https://pay.example".into(),
        ..Default::default()
    };
    let mut rows = (1..=201).map(|n| row(n, "sent")).collect::<Vec<_>>();
    rows.extend((202..=402).map(|n| row(n, "signed")));
    let history = OwnerHistory {
        rows: vec![rows, vec![row(403, "unknown")]],
        ..Default::default()
    };
    let c = Corpus::collect(&scope, &history);
    assert_eq!(c.addresses.len(), 401);
    assert!(!c.addresses.contains_key(&row(201, "sent").to));
    assert!(!c.addresses.contains_key(&row(402, "signed").to));
    assert_eq!(
        c.addresses[&row(202, "signed").to],
        (Payment, "pay.example".into(), String::new())
    );
}
