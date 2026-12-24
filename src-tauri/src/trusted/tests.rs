use super::*;
use crate::store::test_dir;
use serde_json::json;
use store::{addrs_for, insert_for, is_trusted_for, parse_trusted_file, remove_for};

const A: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn record_trusted(addr: &str) {
    if let Ok(owner) = current_root_owner() {
        let _ = trust_addr_for_owner(active_chain().chain_id, &owner, addr);
    }
}

fn owners() -> (WalletOwner, WalletOwner) {
    (
        WalletOwner::parse(A).unwrap(),
        WalletOwner::parse(B).unwrap(),
    )
}

#[test]
fn trusted_list_normalizes_and_dedupes() {
    let (a, _) = owners();
    let mut file = TrustedFileV2::default();
    assert!(!insert_for(&mut file, &a, "  "));
    assert!(file.by_owner.is_empty());
    assert!(insert_for(&mut file, &a, "0xAbCd1234"));
    assert!(!insert_for(&mut file, &a, "0xabcd1234"));
    assert!(!insert_for(&mut file, &a, "  0xABCD1234  "));
    assert!(!insert_for(&mut file, &a, ""));
    assert_eq!(addrs_for(&file, &a), ["0xabcd1234"]);
    assert!(is_trusted_for(&file, &a, "0xAbCd1234"));
}

#[test]
fn trusted_remove_normalizes() {
    let (a, b) = owners();
    let mut file = TrustedFileV2::default();
    assert!(insert_for(&mut file, &a, "0xabcd1234"));
    assert!(insert_for(&mut file, &a, "0xeeff5678"));
    assert!(!remove_for(&mut file, &b, "0xabcd1234"));
    assert!(remove_for(&mut file, &a, "  0xABCD1234  "));
    assert!(!remove_for(&mut file, &a, "0x없는주소"));
    assert!(!remove_for(&mut file, &a, ""));
    assert_eq!(addrs_for(&file, &a), ["0xeeff5678"]);
}

#[test]
fn trusted_revoke_rejects_chain_mismatch() {
    assert!(verify_trusted_chain(8453, 8453).is_ok());
    assert!(verify_trusted_chain(84_532, 8453).is_err());
}

#[test]
fn legacy_arrays_never_grant_trust() {
    let (a, b) = owners();
    for raw in [r#" ["0xAbCd1234"]"#, "[]", "[null,1]"] {
        let file = parse_trusted_file(raw).unwrap();
        assert_eq!(file, TrustedFileV2::default());
        assert!(!is_trusted_for(&file, &a, "0xabcd1234"));
        assert!(!is_trusted_for(&file, &b, "0xabcd1234"));
    }
}

#[test]
fn parsed_and_inserted_addresses_serialize_deterministically() {
    let (a, b) = owners();
    let raw = json!({"v":2,"by_owner":{
        (B):["Y"," x","y "], (A.to_ascii_uppercase()):[" 0xBb ","0xaa","0xBB","  "]
    }});
    let mut file = parse_trusted_file(&raw.to_string()).unwrap();
    assert_eq!(addrs_for(&file, &a), ["0xaa", "0xbb"]);
    assert_eq!(addrs_for(&file, &b), ["x", "y"]);
    assert!(insert_for(&mut file, &a, "0xAB"));
    assert!(insert_for(&mut file, &a, "0x00"));
    let saved = serde_json::to_string(&file).unwrap();
    assert_eq!(
        saved,
        format!(r#"{{"v":2,"by_owner":{{"{A}":["0x00","0xaa","0xab","0xbb"],"{B}":["x","y"]}}}}"#)
    );
    assert_eq!(parse_trusted_file(&saved).unwrap(), file);
}

#[test]
fn rejects_corrupt_files_unknown_versions_and_invalid_owner_keys() {
    for raw in [
        "[",
        r#"["\q"]"#,
        r#"["0xabc",]"#,
        "{",
        "true",
        "null",
        "42",
        "{}",
        r#"{"v":2}"#,
        r#"{"by_owner":{}}"#,
        r#"{"v":1,"by_owner":{}}"#,
        r#"{"v":3,"by_owner":{}}"#,
        r#"{"v":2,"by_owner":[]}"#,
    ] {
        assert!(parse_trusted_file(raw).is_err(), "{raw}");
    }
    for key in ["", "0x1234", "0x0000000000000000000000000000000000000000"] {
        let raw = json!({"v":2,"by_owner":{(A):["0x1"], (key):[]}});
        assert!(parse_trusted_file(&raw.to_string()).is_err());
    }
    for alias in [A, &A.to_ascii_uppercase()] {
        let raw = format!(r#"{{"v":2,"by_owner":{{"{A}":[],"{alias}":["x"]}}}}"#);
        assert!(parse_trusted_file(&raw).is_err());
    }
    for list in [json!(42), json!("0x1"), json!([null])] {
        let raw = json!({"v":2,"by_owner":{(A):list}});
        assert!(parse_trusted_file(&raw.to_string()).is_err());
    }
}

#[test]
fn revoke_is_scoped_to_owner_and_chain() {
    let _dir = test_dir::use_temp("trusted-revoke");
    let (a, b) = owners();
    trust_addr_for_owner(active_chain().chain_id, &a, "0xABC").unwrap();
    assert!(!is_trusted_for_owner(active_chain().chain_id, &b, "0xabc"));
    trust_addr_for_owner(active_chain().chain_id, &b, "0xabc").unwrap();
    let chain = get_trusted_addrs_for_owner(active_chain().chain_id, &a).chain_id;
    assert!(revoke_trusted_for_owner(&a, "0xabc", chain + 1).is_err());
    assert!(is_trusted_for_owner(active_chain().chain_id, &a, "0xabc"));
    let list = revoke_trusted_for_owner(&a, "0xabc", chain).unwrap();
    assert!(list.addrs.is_empty());
    assert!(!is_trusted_for_owner(active_chain().chain_id, &a, "0xabc"));
    assert!(is_trusted_for_owner(active_chain().chain_id, &b, " 0xABC "));
}

#[test]
fn switching_wallets_restores_only_that_seeds_approvals() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("trusted-wallets");
    let switch = |address: &str| {
        let wallet = json!({
            "version":3,"address":address,"salt":"","nonce":"","ciphertext":"",
            "active":1,"accounts":[{"index":1,"address":B}]
        });
        fs::write(dir.0.join("wallet.enc"), wallet.to_string()).unwrap();
    };
    switch(A);
    let chain = active_chain().chain_id;
    let path = trusted_path_for(chain).unwrap();
    fs::write(&path, r#"["0xold"]"#).unwrap();
    assert!(!is_trusted("0xold"));
    record_trusted("0xAa");
    assert!(is_trusted_addr("0xAA".into()));
    switch(B);
    assert!(get_trusted_addrs().addrs.is_empty());
    assert!(!is_trusted("0xAa"));
    record_trusted("0xBb");
    switch(A);
    assert_eq!(get_trusted_addrs().addrs, ["0xaa"]);
    assert!(
        revoke_trusted_for_owner(&current_root_owner().unwrap(), "0xaa", chain)
            .unwrap()
            .addrs
            .is_empty()
    );
    switch(B);
    assert_eq!(get_trusted_addrs().addrs, ["0xbb"]);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("0xold"));
    fs::remove_file(dir.0.join("wallet.enc")).unwrap();
    assert!(!is_trusted("0xbb"));
    assert!(get_trusted_addrs().addrs.is_empty());
    record_trusted("0xcc");
    assert!(remove_trusted_addr("0xbb".into(), None, None).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
}

#[test]
fn unreadable_trust_data_denies_queries_and_survives_updates() {
    let _dir = test_dir::use_temp("trusted-corrupt");
    let (a, _) = owners();
    let chain = active_chain().chain_id;
    let path = trusted_path_for(chain).unwrap();
    fs::write(&path, "{").unwrap();
    assert!(!is_trusted_for_owner(active_chain().chain_id, &a, "0x1"));
    assert!(get_trusted_addrs_for_owner(active_chain().chain_id, &a)
        .addrs
        .is_empty());
    assert!(trust_addr_for_owner(active_chain().chain_id, &a, "0x1").is_err());
    assert!(revoke_trusted_for_owner(&a, "0x1", chain).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
}

#[test]
fn first_approval_preserves_only_the_original_legacy_array() {
    let _dir = test_dir::use_temp("trusted-legacy");
    let (a, b) = owners();
    for chain in [84_532, 8_453] {
        let path = trusted_path_for(chain).unwrap();
        let backup = path.with_extension("legacy.json");
        let raw = format!("  [\n  \"{A}\"\n]\n");
        fs::write(&path, &raw).unwrap();
        assert!(!is_trusted_for_owner(chain, &a, A));
        assert!(get_trusted_addrs_for_owner(chain, &a).addrs.is_empty());
        assert!(!backup.exists());

        trust_addr_for_owner(chain, &a, B).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), raw);
        assert!(fs::metadata(&backup).unwrap().permissions().readonly());
        let active: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(active, json!({"v":2, "by_owner":{(A):[B]}}));
        assert!(!is_trusted_for_owner(chain, &a, A));
        assert!(!is_trusted_for_owner(chain, &b, B));

        fs::write(&path, "[]").unwrap();
        trust_addr_for_owner(chain, &b, B).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), raw);
        fs::remove_file(&path).unwrap();
        assert!(!is_trusted_for_owner(chain, &a, A));
    }
}

#[test]
fn legacy_backup_stays_read_only_when_directory_sync_fails() {
    let _dir = test_dir::use_temp("trusted-backup-sync");
    let (a, _) = owners();
    let chain = active_chain().chain_id;
    let path = trusted_path_for(chain).unwrap();
    let backup = path.with_extension("legacy.json");
    let raw = json!([A]).to_string();
    fs::write(&path, &raw).unwrap();
    crate::store::fault::next(crate::store::fault::Fail::NotDurable);
    trust_addr_for_owner(chain, &a, B).unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), raw);
    assert!(fs::metadata(&backup).unwrap().permissions().readonly());
    let active: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(active, json!({"v": 2, "by_owner": {(A): [B]}}));
}

#[test]
fn failed_legacy_backup_does_not_block_approval() {
    let _dir = test_dir::use_temp("trusted-backup-failure");
    let (a, _) = owners();
    let chain = active_chain().chain_id;
    let path = trusted_path_for(chain).unwrap();
    fs::write(&path, json!([A]).to_string()).unwrap();
    crate::store::fault::next(crate::store::fault::Fail::NotWritten);
    trust_addr_for_owner(chain, &a, B).unwrap();
    assert!(!path.with_extension("legacy.json").exists());
    assert_eq!(get_trusted_addrs_for_owner(chain, &a).addrs, [B]);
}

const PAY: &str = "0x4444444444444444444444444444444444444444";

#[test]
fn seller_pairs_parse_normalized_and_stay_absent_when_empty() {
    let (a, b) = owners();
    let raw = json!({"v":2,"by_owner":{(A):[]},"sellers_by_owner":{
        (A):[
            {"origin":"https://B.example:443","pay_to":PAY.to_ascii_uppercase().replace("0X", "0x")},
            {"origin":"https://a.example","pay_to":PAY},
            {"origin":"https://b.example","pay_to":PAY}
        ],
        (B):[]
    }});
    let file = parse_trusted_file(&raw.to_string()).unwrap();
    let list = store::sellers_for(&file, &a);
    assert_eq!(
        list.iter().map(|s| s.origin.as_str()).collect::<Vec<_>>(),
        ["https://a.example", "https://b.example"]
    );
    assert!(list.iter().all(|s| s.pay_to == PAY));
    assert!(store::sellers_for(&file, &b).is_empty());
    assert!(!file.sellers_by_owner.contains_key(B));
    let saved = serde_json::to_string(&file).unwrap();
    assert_eq!(parse_trusted_file(&saved).unwrap(), file);
    // 판매자 쌍이 없으면 기존 파일과 같은 바이트로 저장한다.
    let plain = parse_trusted_file(&json!({"v":2,"by_owner":{(A):[B]}}).to_string()).unwrap();
    assert!(!serde_json::to_string(&plain).unwrap().contains("sellers_by_owner"));

    for bad in [
        json!({(A):[{"origin":"https://xn--80ak6aa92e.com","pay_to":PAY}]}),
        json!({(A):[{"origin":"https://*.example","pay_to":PAY}]}),
        json!({(A):[{"origin":"https://a.example/path","pay_to":PAY}]}),
        json!({(A):[{"origin":PAY,"pay_to":PAY}]}),
        json!({(A):[{"origin":"https://a.example","pay_to":"0x1"}]}),
        json!({(A):[{"origin":"https://a.example","pay_to":PAY,"x":1}]}),
        json!({(A):[["https://a.example", PAY]]}),
        json!({"0x1234":[]}),
        json!([]),
    ] {
        let raw = json!({"v":2,"by_owner":{},"sellers_by_owner":bad});
        assert!(parse_trusted_file(&raw.to_string()).is_err(), "{bad}");
    }
    let dup = format!(
        r#"{{"v":2,"by_owner":{{}},"sellers_by_owner":{{"{A}":[],"{}":[]}}}}"#,
        A.to_ascii_uppercase().replace("0X", "0x")
    );
    assert!(parse_trusted_file(&dup).is_err());
}

#[test]
fn similar_address_corpus_includes_allowed_seller_pay_to() {
    let _dir = test_dir::use_temp("trusted-known");
    let (a, _) = owners();
    let chain = active_chain().chain_id;
    let raw = json!({"v":2,"by_owner":{(A):[B]},"sellers_by_owner":{
        (A):[{"origin":"https://a.example","pay_to":PAY},{"origin":"https://b.example","pay_to":B}]
    }});
    fs::write(trusted_path_for(chain).unwrap(), raw.to_string()).unwrap();
    assert_eq!(checked_known_addrs(chain, &a).unwrap(), [PAY, B]);
    let view = get_trusted_addrs_for_owner(chain, &a);
    assert_eq!(view.addrs, [B]);
    assert_eq!(view.sellers.len(), 2);
    let pair = TrustedSeller::normalize("https://a.example", PAY).unwrap();
    assert!(is_trusted_seller_for_owner(chain, &a, &pair));
    let moved = TrustedSeller::normalize("https://a.example", B).unwrap();
    assert!(!is_trusted_seller_for_owner(chain, &a, &moved));
}

#[test]
fn trust_choice_is_refused_when_its_evidence_is_shaky() {
    use crate::ipc::risk::{Risk, UnverifiedField::*};
    use crate::policy::{TaintReason, KIND_TRANSFER, KIND_X402};
    let tainted = Risk::Tainted {
        source: "https://x.example".into(),
        reason: TaintReason::Body,
    };
    let moved = Risk::PayToChanged {
        host: "a.example".into(),
        known: vec![],
        more: 0,
    };
    let un = |what| Risk::Unverified { what };
    for risk in [&tainted, &moved, &un(Resource), &un(Owner), &un(History), &un(Trusted), &un(Taint)] {
        assert!(risk_blocks_trust(KIND_X402, risk), "{risk:?}");
    }
    assert!(!risk_blocks_trust(KIND_X402, &un(Corpus)));
    for risk in [&tainted, &un(Owner), &un(Trusted), &un(Taint)] {
        assert!(risk_blocks_trust(KIND_TRANSFER, risk), "{risk:?}");
    }
    for risk in [&un(History), &un(Resource), &moved] {
        assert!(!risk_blocks_trust(KIND_TRANSFER, risk), "{risk:?}");
    }
    for risk in [
        Risk::Rapid { count: 4, mins: 10 },
        Risk::Repeat { secs: 1 },
        Risk::SimilarAddress { matches: vec![] },
    ] {
        assert!(!risk_blocks_trust(KIND_X402, &risk));
    }
    let req = |kind: &str, resource: &str, to: &str| -> PaymentRequest {
        serde_json::from_value(json!({
            "id":"t1", "token":"USDC", "to":to, "amount":"1", "memo":"", "created":1,
            "kind":kind, "resource":resource
        }))
        .unwrap()
    };
    assert!(request_seller(&req(KIND_X402, "https://a.example/p?q=1", PAY)).is_ok());
    assert!(request_seller(&req(KIND_X402, "https://xn--80ak6aa92e.com/p", PAY)).is_err());
    assert!(request_seller(&req(KIND_X402, "https://a.example/p", "0x1")).is_err());
    let report = crate::ipc::risk::RiskReport {
        review_id: String::new(),
        request_digest: String::new(),
        risks: vec![tainted],
    };
    assert!(can_trust_request(&req(KIND_TRANSFER, "", PAY), &report).is_err());
    let clean = crate::ipc::risk::RiskReport {
        risks: vec![],
        ..report
    };
    assert!(can_trust_request(&req(KIND_TRANSFER, "", PAY), &clean).is_ok());
    assert!(can_trust_request(&req(KIND_TRANSFER, "", "0x1"), &clean).is_err());
    assert!(can_trust_request(&req("other", "", PAY), &clean).is_err());
}

#[test]
fn remove_trusted_addr_requires_matching_expected_chain_id() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("trusted-expected-chain");
    crate::wallet::fixture_wallet();
    let chain = active_chain().chain_id;
    let owner = current_root_owner().unwrap();
    trust_addr_for_owner(chain, &owner, B).unwrap();
    let check = crate::seal::commands::seal_check();
    crate::seal::commands::seal_accept("pw".into(), check.digest.unwrap()).unwrap();
    assert_eq!(
        remove_trusted_addr(B.into(), Some("pw".into()), None)
            .err()
            .as_deref(),
        Some(crate::seal::STALE)
    );
    let other = if chain == 8453 { 84532 } else { 8453 };
    assert_eq!(
        remove_trusted_addr(B.into(), Some("pw".into()), Some(other))
            .err()
            .as_deref(),
        Some(crate::seal::STALE)
    );
    assert!(is_trusted(B));
    remove_trusted_addr(B.into(), Some("pw".into()), Some(chain)).unwrap();
    assert!(!is_trusted(B));
}
