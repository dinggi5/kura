use super::*;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// id가 일치하는 요청만 삭제하고 Absent·OtherRequest·IoError 결과를 구분한다.
#[test]
fn remove_request_if_mine_classifies_outcomes() {
    let dir = std::env::temp_dir().join(format!(
        "kura-req-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("payment_request.json");
    assert_eq!(remove_request_if_mine(&p, "A"), RemoveOutcome::Absent);
    assert!(RemoveOutcome::Absent.confirmed_gone());

    std::fs::write(&p, r#"{"id":"B","to":"0x1"}"#).unwrap();
    assert_eq!(remove_request_if_mine(&p, "A"), RemoveOutcome::OtherRequest);
    assert!(RemoveOutcome::OtherRequest.confirmed_gone());
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        r#"{"id":"B","to":"0x1"}"#
    );

    assert_eq!(remove_request_if_mine(&p, "B"), RemoveOutcome::Removed);
    assert!(RemoveOutcome::Removed.confirmed_gone());
    assert!(!p.exists());
    assert_eq!(remove_request_if_mine(&p, "B"), RemoveOutcome::Absent);

    // 손상된 요청은 감시자가 격리할 수 있도록 보존한다.
    std::fs::write(&p, "{ 깨진 JSON").unwrap();
    assert_eq!(remove_request_if_mine(&p, "B"), RemoveOutcome::IoError);
    assert!(!RemoveOutcome::IoError.confirmed_gone());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ 깨진 JSON");
    std::fs::remove_file(&p).unwrap();

    // 읽기 전용 디렉터리에서는 ID가 일치해도 회수를 확정할 수 없다.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&p, r#"{"id":"C","to":"0x1"}"#).unwrap();
        let ro = std::fs::Permissions::from_mode(0o500);
        let rw = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&dir, ro).unwrap();
        let outcome = remove_request_if_mine(&p, "C");
        std::fs::set_permissions(&dir, rw).unwrap();
        assert_eq!(outcome, RemoveOutcome::IoError);
        assert!(p.exists());
        std::fs::remove_file(&p).unwrap();
    }

    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert!(dir.join("payment_request.lock").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

fn dep(key: &str, ts: u64) -> Deposit {
    Deposit {
        ts,
        token: "USDC".into(),
        from: "0xFrom".into(),
        amount: "2".into(),
        tx: format!("0x{key}"),
        block: ts,
        key: key.into(),
    }
}

// 입금과 보낸 기록을 시각순으로 안정 정렬해 합친다.
#[test]
fn received_merges_by_time() {
    let sent = |ts: u64, tag: &str| HistoryEntry {
        ts,
        token: "USDC".into(),
        to: "0x0".into(),
        amount: "1".into(),
        status: "sent".into(),
        detail: tag.into(),
        settle_tx: String::new(),
        ..Default::default()
    };
    let out = merge_received(
        vec![sent(9, "a"), sent(5, "b"), sent(1, "c")],
        &[dep("tx", 5)],
    );
    let tags: Vec<_> = out
        .iter()
        .map(|e| (e.status.as_str(), e.detail.as_str()))
        .collect();
    assert_eq!(
        tags,
        [
            ("sent", "a"),
            ("sent", "b"),
            ("received", "0xtx"),
            ("sent", "c")
        ]
    );
    assert_eq!(out[2].to, "0xFrom");
}

// 금고 충전·회수 tx 와 같은 해시의 입금은 한 번만 보인다.
#[test]
fn merge_received_drops_vault_inflow_duplicates() {
    let hash = format!("0x{}", "ab".repeat(32));
    let other = format!("0x{}", "cd".repeat(32));
    let vault = |action: &str, status: &str, detail: &str| HistoryEntry {
        ts: 10,
        token: "USDC".into(),
        amount: "1".into(),
        status: status.into(),
        detail: detail.into(),
        vault_action: action.into(),
        ..Default::default()
    };
    let deposit = |tx: &str| Deposit {
        tx: tx.into(),
        ..dep("k", 10)
    };
    let upper = hash.to_ascii_uppercase().replacen("0X", "0x", 1);
    let out = merge_received(
        vec![vault("vault_pull", "sent", &hash)],
        &[deposit(&upper), deposit(&other), deposit("")],
    );
    assert_eq!(out.len(), 3);
    assert_eq!(out.iter().filter(|e| e.status == "received").count(), 2);
    for (action, status) in [
        ("vault_withdraw", "unknown"),
        ("vault_deposit", "sent"),
        ("vault_pull", "failed"),
        ("", "sent"),
    ] {
        let out = merge_received(vec![vault(action, status, &hash)], &[deposit(&hash)]);
        let dropped = action == "vault_withdraw";
        assert_eq!(out.len(), if dropped { 1 } else { 2 }, "{action} {status}");
    }
    let out = merge_received(vec![vault("vault_pull", "sent", "bad")], &[deposit(&hash)]);
    assert_eq!(out.len(), 2);
}

// vault_action 이 없는 구버전 기록도 읽히고, 빈 값은 다시 쓸 때 생략한다.
#[test]
fn history_entry_vault_action_is_backward_compatible() {
    let old = r#"{"ts":1,"token":"USDC","to":"0x0","amount":"1","status":"sent","detail":"x"}"#;
    let e: HistoryEntry = serde_json::from_str(old).unwrap();
    assert!(e.vault_action.is_empty());
    assert!(!serde_json::to_string(&e).unwrap().contains("vault_action"));
    let tagged = HistoryEntry {
        vault_action: "vault_pull".into(),
        ..e
    };
    let json = serde_json::to_string(&tagged).unwrap();
    assert!(json.contains(r#""vault_action":"vault_pull""#));
    assert_eq!(serde_json::from_str::<HistoryEntry>(&json).unwrap(), tagged);
}

// 입금 기록 읽기는 없음과 손상을 구분하고 소유자가 다르면 제외한다.
#[test]
fn deposit_log_missing_broken_and_foreign() {
    let dir = std::env::temp_dir().join(format!("kura-deplog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("deposits-8453.json");
    assert_eq!(read_deposit_log(&path), Ok(None));
    std::fs::write(&path, "{ 반쪽").unwrap();
    assert!(read_deposit_log(&path).is_err());
    assert!(deposits_of(&path, "0xAbc").is_empty());
    let log = DepositLog {
        address: "0xAbC".into(),
        items: vec![dep("k", 1)],
    };
    std::fs::write(&path, serde_json::to_string(&log).unwrap()).unwrap();
    assert_eq!(deposits_of(&path, "0xabc").len(), 1);
    assert!(deposits_of(&path, "0xOther").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

// 데이터 디렉터리 해석과 ERC-8004 조회 스위치 파싱을 검증한다.
#[test]
fn data_dir_and_agent_lookup() {
    assert_eq!(
        data_dir_in(Path::new("/Users/x")),
        PathBuf::from("/Users/x/.kura")
    );
    assert_eq!(data_dir_label(Path::new("/Users/x/.kura")), "~/.kura");
    assert_eq!(data_dir_label(Path::new("/Users/x/.jigap")), "~/.jigap");
    assert_eq!(data_dir_label(Path::new("/tmp/kura-test")), "~/.kura");
    assert!(agent_lookup_in(r#"{"chain_id":8453}"#));
    assert!(agent_lookup_in("{ 깨진 JSON"));
    assert!(agent_lookup_in(r#"{"agent_lookup":true}"#));
    assert!(!agent_lookup_in(r#"{"agent_lookup":false}"#));
    assert!(!agent_lookup_in(
        r#"{"single_usdc":5,"agent_lookup":false}"#
    ));
    assert!(agent_lookup_in(r#"{"agent_lookup":"false"}"#));
    assert!(agent_lookup_for(&SettingsFile::Missing));
    assert!(agent_lookup_for(&SettingsFile::Unreadable));
    assert!(!agent_lookup_for(&SettingsFile::Text(
        r#"{"agent_lookup":false}"#.to_string()
    )));
}

// 신규 설치(~/.kura)와 기존 설치(~/.jigap) 호환, 경계·권한·심볼릭 링크 시나리오를 검증한다.
#[test]
fn data_dir_in_prefers_existing_legacy_wallet_and_defaults_new_to_kura() {
    let base = std::env::temp_dir().join(format!(
        "kura-datadir-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let reset = |name: &str| {
        let home = base.join(name);
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        home
    };

    // 1) 신규 설치(둘 다 없음) -> ~/.kura
    let h1 = reset("fresh");
    assert_eq!(data_dir_in(&h1), h1.join(".kura"));

    // 2) 기존 ~/.jigap 지갑만 있음 -> ~/.jigap 유지
    let h2 = reset("legacy_wallet");
    fs::create_dir_all(h2.join(".jigap")).unwrap();
    fs::write(h2.join(".jigap/wallet.enc"), "{}").unwrap();
    assert_eq!(data_dir_in(&h2), h2.join(".jigap"));

    // 3) 기존 ~/.jigap 지갑이 있는데 빈 ~/.kura 폴더가 함께 있음 -> ~/.jigap 보호
    fs::create_dir_all(h2.join(".kura")).unwrap();
    assert_eq!(data_dir_in(&h2), h2.join(".jigap"));

    // 4) 평문 구버전 wallet.json도 기존 지갑으로 보호
    let h3 = reset("legacy_plain");
    fs::create_dir_all(h3.join(".jigap")).unwrap();
    fs::write(h3.join(".jigap/wallet.json"), "{}").unwrap();
    fs::create_dir_all(h3.join(".kura")).unwrap();
    assert_eq!(data_dir_in(&h3), h3.join(".jigap"));

    // 5) 양쪽 모두 지갑 파일이 있으면 ~/.kura 우선
    let h4 = reset("both_wallets");
    fs::create_dir_all(h4.join(".jigap")).unwrap();
    fs::write(h4.join(".jigap/wallet.enc"), "{}").unwrap();
    fs::create_dir_all(h4.join(".kura")).unwrap();
    fs::write(h4.join(".kura/wallet.enc"), "{}").unwrap();
    assert_eq!(data_dir_in(&h4), h4.join(".kura"));

    // 6) 지갑 없는 기존 ~/.jigap 폴더만 있으면 ~/.jigap 유지
    let h5 = reset("legacy_dir_only");
    fs::create_dir_all(h5.join(".jigap")).unwrap();
    fs::write(h5.join(".jigap/settings.json"), "{}").unwrap();
    assert_eq!(data_dir_in(&h5), h5.join(".jigap"));

    // 7) 초기 설정 중인 ~/.kura(app.lock 등)가 있고 지갑 없는 ~/.jigap이 생기면 ~/.kura 유지
    let h6 = reset("new_setup_with_stray_legacy");
    fs::create_dir_all(h6.join(".kura")).unwrap();
    fs::write(h6.join(".kura/app.lock"), "").unwrap();
    fs::create_dir_all(h6.join(".jigap")).unwrap();
    assert_eq!(data_dir_in(&h6), h6.join(".kura"));

    // 8) ~/.jigap이 일반 파일이면 무시하고 ~/.kura 선택; ~/.kura가 일반 파일이고 ~/.jigap에 지갑이 있으면 ~/.jigap
    let h7 = reset("regular_files");
    fs::write(h7.join(".jigap"), "not-a-dir").unwrap();
    assert_eq!(data_dir_in(&h7), h7.join(".kura"));
    fs::remove_file(h7.join(".jigap")).unwrap();
    fs::write(h7.join(".kura"), "not-a-dir").unwrap();
    fs::create_dir_all(h7.join(".jigap")).unwrap();
    fs::write(h7.join(".jigap/wallet.enc"), "{}").unwrap();
    assert_eq!(data_dir_in(&h7), h7.join(".jigap"));

    // 9) Unix: 권한 박탈(chmod 000)은 보수적으로 지갑 존재로 취급, 정상 심볼릭 링크 보존, 깨진 링크 무시
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let h8 = reset("chmod_legacy");
        let leg = h8.join(".jigap");
        fs::create_dir_all(&leg).unwrap();
        fs::write(leg.join("wallet.enc"), "{}").unwrap();
        fs::set_permissions(&leg, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(data_dir_in(&h8), leg);
        fs::set_permissions(&leg, fs::Permissions::from_mode(0o700)).unwrap();

        let h9 = reset("chmod_kura");
        let kur = h9.join(".kura");
        let leg9 = h9.join(".jigap");
        fs::create_dir_all(&kur).unwrap();
        fs::create_dir_all(&leg9).unwrap();
        fs::write(leg9.join("wallet.enc"), "{}").unwrap();
        fs::set_permissions(&kur, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(data_dir_in(&h9), kur);
        fs::set_permissions(&kur, fs::Permissions::from_mode(0o700)).unwrap();

        let h10 = reset("symlink_legacy");
        let real = h10.join("external_wallet");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("wallet.enc"), "{}").unwrap();
        symlink(&real, h10.join(".jigap")).unwrap();
        assert_eq!(data_dir_in(&h10), h10.join(".jigap"));

        let h11 = reset("dangling_legacy");
        symlink(h11.join("missing_target"), h11.join(".jigap")).unwrap();
        assert_eq!(data_dir_in(&h11), h11.join(".kura"));
    }

    let _ = fs::remove_dir_all(&base);
}

// 구버전 HistoryEntry(신규 필드 누락) 호환 역직렬화를 검증한다.
#[test]
fn history_entry_roundtrips() {
    let json = r#"{"ts":1780623842,"token":"USDC","to":"0xabc","amount":"1","status":"sent","detail":"0xhash"}"#;
    let e: HistoryEntry = serde_json::from_str(json).unwrap();
    assert_eq!(e.token, "USDC");
    assert_eq!(e.status, "sent");
    assert_eq!(e.ts, 1780623842);
    assert_eq!(e.settle_tx, "");
    assert_eq!(e.spend_owner, None);
    let encoded = serde_json::to_value(&e).unwrap();
    assert!(encoded.get("spend_owner").is_none());
    let back: HistoryEntry = serde_json::from_value(encoded).unwrap();
    assert_eq!(back.to, "0xabc");
}

// 에러 메시지의 URL(API 키 포함)이 `[RPC]`로 치환되는지 검증한다.
#[test]
fn redact_hides_url_api_key() {
    assert_eq!(
        redact_urls("RPC 연결 실패: https://base-sepolia.g.alchemy.com/v2/SUPERSECRETKEY"),
        "RPC 연결 실패: [RPC]",
    );
    let red = redact_urls("error sending request for url (https://h/v2/KEY): connection closed");
    assert!(!red.contains("KEY"), "키가 남음: {red}");
    assert!(
        red.contains("[RPC]") && red.contains("connection closed"),
        "형태 깨짐: {red}"
    );
}

// 대소문자·sub-delim(콤마)·ws/wss 스킴의 URL 마스킹을 검증한다.
#[test]
fn redact_handles_case_subdelims_and_ws() {
    assert_eq!(
        redact_urls("x HTTPS://BASE.g.ALCHEMY.com/v2/KEY y"),
        "x [RPC] y"
    );
    let red = redact_urls("https://rpc.example/rpc?x=a,api_key=SECRET done");
    assert!(!red.contains("SECRET"), "콤마 뒤 키가 남음: {red}");
    assert_eq!(red, "[RPC] done");
    assert_eq!(redact_urls("wss://node/abc end"), "[RPC] end");
}

// URL이 아닌 문자열과 빈 scheme은 원문 그대로 유지한다.
#[test]
fn redact_leaves_non_urls() {
    assert_eq!(
        redact_urls("주소 파싱 실패: bad input"),
        "주소 파싱 실패: bad input"
    );
    assert_eq!(redact_urls("just :// floating"), "just :// floating");
    assert_eq!(
        redact_urls("잔액 조회 실패: https://x/y 입니다"),
        "잔액 조회 실패: [RPC] 입니다"
    );
}

// 다른 필드가 손상되어도 `chain_id`만 읽고 미지원 ID는 정규화하지 않는다.
#[test]
fn chain_id_in_reads_only_chain_id() {
    assert_eq!(chain_id_in(r#"{"chain_id":8453}"#), BASE_MAINNET_ID);
    assert_eq!(chain_id_in(r#"{"chain_id":84532}"#), BASE_SEPOLIA_ID);
    assert_eq!(chain_id_in(r#"{"single_usdc":"5"}"#), BASE_SEPOLIA_ID);
    assert_eq!(chain_id_in("{ 깨진 JSON"), BASE_SEPOLIA_ID);
    assert_eq!(chain_id_in(""), BASE_SEPOLIA_ID);
    assert_eq!(chain_id_in(r#"{"chain_id":"8453"}"#), BASE_SEPOLIA_ID);
    assert_eq!(
        chain_id_in(r#"{"single_usdc":5,"chain_id":8453}"#),
        BASE_MAINNET_ID
    );
    assert_eq!(
        chain_id_in(r#"{"daily_usdc":"20","chain_id":5042002}"#),
        5_042_002
    );
    assert_eq!(chain_id_in(r#"{"chain_id":5042}"#), 5042);
    assert_eq!(chain_id_in(r#"{"chain_id":1}"#), 1);
    assert!(is_legacy_arc_chain(5042));
    assert!(is_legacy_arc_chain(5_042_002));
    assert!(!is_legacy_arc_chain(BASE_MAINNET_ID));
    assert!(!is_legacy_arc_chain(BASE_SEPOLIA_ID));
    assert!(!is_legacy_arc_chain(1));
}

// 신규 설치(메인넷), 기존 설치(테스트넷), 읽기 실패(테스트넷) 분기를 검증한다.
#[test]
fn chain_id_for_splits_new_legacy_and_broken() {
    assert_eq!(
        chain_id_for(&SettingsFile::Missing, || false),
        BASE_MAINNET_ID
    );
    assert_eq!(
        chain_id_for(&SettingsFile::Missing, || true),
        BASE_SEPOLIA_ID
    );
    assert_eq!(
        chain_id_for(&SettingsFile::Unreadable, || unreachable!()),
        BASE_SEPOLIA_ID
    );
    let text = |s: &str| SettingsFile::Text(s.to_string());
    assert_eq!(
        chain_id_for(&text(r#"{"chain_id":8453}"#), || unreachable!()),
        BASE_MAINNET_ID
    );
    assert_eq!(
        chain_id_for(&text("{ 깨진 JSON"), || unreachable!()),
        BASE_SEPOLIA_ID
    );
}

// `rpc_url_in`은 다른 필드 손상을 무시하되 `chain_id`가 미지원·손상이면 지정 RPC를 버린다.
#[test]
fn rpc_url_in_reads_only_rpc_url() {
    assert_eq!(
        rpc_url_in(r#"{"rpc_url":"https://example.invalid/v2/KEY"}"#),
        "https://example.invalid/v2/KEY"
    );
    assert_eq!(
        rpc_url_in(r#"{"rpc_url":"  https://x.invalid  "}"#),
        "https://x.invalid"
    );
    assert_eq!(rpc_url_in(r#"{"chain_id":8453}"#), "");
    assert_eq!(rpc_url_in(r#"{"rpc_url":""}"#), "");
    assert_eq!(rpc_url_in("{ 깨진 JSON"), "");
    assert_eq!(rpc_url_in(""), "");
    assert_eq!(rpc_url_in(r#"{"rpc_url":7}"#), "");
    assert_eq!(
        rpc_url_in(
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#
        ),
        "http://127.0.0.1:8545"
    );
    let custom = r#""rpc_url":"https://base-mainnet.example/v2/KEY""#;
    assert_eq!(
        rpc_url_in(&format!(r#"{{"chain_id":"8453",{custom}}}"#)),
        ""
    );
    assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":null,{custom}}}"#)), "");
    assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":1,{custom}}}"#)), "");
    assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":5042,{custom}}}"#)), "");
    assert_eq!(
        rpc_url_in(&format!(r#"{{"chain_id":5042002,{custom}}}"#)),
        ""
    );
    assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":-1,{custom}}}"#)), "");
    assert_eq!(
        rpc_url_in(&format!(r#"{{"chain_id":84532,"chain_id":8453,{custom}}}"#)),
        ""
    );
    assert_eq!(
        rpc_url_in(&format!(
            r#"{{"chain_id":8453,{custom},"rpc_url":"https://other.invalid"}}"#
        )),
        ""
    );
    assert_eq!(
        rpc_url_in(&format!(r#"{{"chain_id":8453.0,{custom}}}"#)),
        ""
    );
    for id in SUPPORTED_CHAIN_IDS {
        assert_eq!(
            rpc_url_in(&format!(r#"{{"chain_id":{id},{custom}}}"#)),
            "https://base-mainnet.example/v2/KEY"
        );
    }
    assert_eq!(
        rpc_url_in(&format!("{{{custom}}}")),
        "https://base-mainnet.example/v2/KEY"
    );
    assert_eq!(rpc_url_for(&SettingsFile::Missing), "");
    assert_eq!(rpc_url_for(&SettingsFile::Unreadable), "");
    assert_eq!(
        rpc_url_for(&SettingsFile::Text(
            r#"{"rpc_url":"https://x.invalid"}"#.to_string()
        )),
        "https://x.invalid"
    );
}

// 불변식: 지정 RPC가 유지된 파일은 반드시 지원 목록 안의 `chain_id`로 해석되어야 한다.
#[test]
fn rpc_kept_implies_chain_recognized() {
    let rpc = r#""rpc_url":"https://base-mainnet.example/v2/KEY""#;
    let cases = [
        format!("{{{rpc}}}"),
        format!(r#"{{"chain_id":8453,{rpc}}}"#),
        format!(r#"{{"chain_id":84532,{rpc}}}"#),
        format!(r#"{{"chain_id":5042002,{rpc}}}"#),
        format!(r#"{{"chain_id":5042,{rpc}}}"#),
        format!(r#"{{"chain_id":1,{rpc}}}"#),
        format!(r#"{{"chain_id":"8453",{rpc}}}"#),
        format!(r#"{{"chain_id":null,{rpc}}}"#),
        format!(r#"{{"chain_id":8453.0,{rpc}}}"#),
        format!(r#"{{"chain_id":-8453,{rpc}}}"#),
        format!(r#"{{"chain_id":84532,"chain_id":8453,{rpc}}}"#),
        format!(r#"{{"chain_id":8453,"chain_id":84532,{rpc}}}"#),
        format!(r#"{{"chain_id":8453,{rpc},{rpc}}}"#),
        format!(r#"{{"single_usdc":5,"chain_id":8453,{rpc}}}"#),
        format!(r#"[{{"chain_id":8453,{rpc}}}]"#),
        "{ 깨진 JSON".to_string(),
    ];
    for text in &cases {
        let kept = !rpc_url_in(text).is_empty();
        let chain = chain_id_in(text);
        if kept {
            assert!(
                SUPPORTED_CHAIN_IDS.contains(&chain),
                "RPC 는 살았는데 체인은 못 알아봄: {text}"
            );
        }
    }
    assert!(!rpc_url_in(&cases[1]).is_empty());
    assert!(!rpc_url_in(&cases[0]).is_empty());
}

// 다른 체인이 강제된 경우 커스텀 RPC 대신 공식 RPC를 선택한다.
#[test]
fn pick_rpc_drops_custom_when_env_forces_other_chain() {
    let custom = "https://base-mainnet.example/v2/KEY";
    let default = "https://sepolia.base.org";
    assert_eq!(pick_rpc(custom, false, default), custom);
    assert_eq!(pick_rpc("", false, default), default);
    assert_eq!(pick_rpc("", true, default), default);
    assert_eq!(pick_rpc(custom, true, default), default);
}

// Missing·Text·Unreadable(디렉터리 읽기) 분류와 지갑 존재 판별을 검증한다.
#[test]
fn settings_file_read_classifies_io() {
    let dir = std::env::temp_dir().join(format!("kura-policy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(
        SettingsFile::read(&dir.join("settings.json")),
        SettingsFile::Missing
    );
    std::fs::write(dir.join("settings.json"), r#"{"chain_id":8453}"#).unwrap();
    assert_eq!(
        SettingsFile::read(&dir.join("settings.json")),
        SettingsFile::Text(r#"{"chain_id":8453}"#.to_string())
    );
    assert_eq!(SettingsFile::read(&dir), SettingsFile::Unreadable);
    assert!(!wallet_exists_in(&dir));
    std::fs::write(dir.join("wallet.json"), "{}").unwrap();
    assert!(wallet_exists_in(&dir));
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        std::fs::remove_file(dir.join("wallet.json")).unwrap();
        assert!(!wallet_exists_in(&dir));
        symlink(dir.join("missing.enc"), dir.join("wallet.enc")).unwrap();
        assert!(path_present(&dir.join("wallet.enc")));
        assert!(wallet_exists_in(&dir));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// 기본 체인·계정 0은 접미사 없이, 그 외는 체인·계정 접미를 붙인다.
#[test]
fn data_file_names_keep_defaults_and_suffix_others() {
    assert_eq!(chain_file_name(BASE_SEPOLIA_ID, "history"), "history.json");
    assert_eq!(
        chain_file_name(BASE_MAINNET_ID, "history"),
        "history-8453.json"
    );
    assert_eq!(account_file_name("history.json", 0), "history.json");
    assert_eq!(
        account_file_name("history-8453.json", 0),
        "history-8453.json"
    );
    assert_eq!(account_file_name("history.json", 2), "history-a2.json");
    assert_eq!(
        account_file_name("history-8453.json", 3),
        "history-8453-a3.json"
    );
    assert_eq!(
        account_file_name(&chain_file_name(BASE_MAINNET_ID, "history"), 2),
        "history-8453-a2.json"
    );
}

// 계정 목록이 없는 구버전 파일은 계정 0 하나로 정규화한다.
#[test]
fn legacy_wallet_normalizes_to_single_account() {
    let list = normalize_accounts("0xAbc", &[]);
    assert_eq!(
        list,
        vec![Account {
            index: 0,
            address: "0xAbc".into(),
            label: String::new()
        }]
    );
    assert_eq!(pick_active(&list, 0).address, "0xAbc");
    assert_eq!(pick_active(&list, 7).index, 0);
}

// 계정 정규화의 정렬·중복 제거·계정 0 주소 우선·활성 폴백을 검증한다.
#[test]
fn accounts_sorted_zero_from_address_and_active_fallback() {
    let listed = vec![
        Account {
            index: 2,
            address: "0xTwo".into(),
            label: "AI".into(),
        },
        Account {
            index: 0,
            address: "0xStale".into(),
            label: "나".into(),
        },
        Account {
            index: 1,
            address: "0xOne".into(),
            label: String::new(),
        },
        Account {
            index: 2,
            address: "0xDup".into(),
            label: String::new(),
        },
    ];
    let list = normalize_accounts("0xZero", &listed);
    assert_eq!(
        list.iter().map(|a| a.index).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(list[0].address, "0xZero");
    assert_eq!(list[0].label, "나");
    assert_eq!(list[2].address, "0xTwo");
    assert_eq!(pick_active(&list, 2).address, "0xTwo");
    assert_eq!(pick_active(&list, 9).index, 0);
}

// 시도 기록 상태별 재승인 허용 여부와 시간 초과 후 판정을 검증한다.
#[test]
fn attempt_retry_and_timeout_rules() {
    let mk = |state: &str| AttemptRecord {
        v: 1,
        id: "1".into(),
        state: state.into(),
        kind: "transfer".into(),
        chain_id: BASE_MAINNET_ID,
        started: 1,
        updated: 1,
        status: String::new(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: None,
    };
    assert!(attempt_allows_retry(None));
    assert!(attempt_allows_retry(Some(&mk(ATTEMPT_FAILED))));
    assert!(attempt_allows_retry(Some(&mk(ATTEMPT_HANDED))));
    assert_eq!(
        after_timeout(Some(&mk(ATTEMPT_HANDED))),
        AfterTimeout::NothingSent
    );
    for s in [ATTEMPT_SENDING, ATTEMPT_DONE, ATTEMPT_UNKNOWN, "weird"] {
        assert!(
            !attempt_allows_retry(Some(&mk(s))),
            "{s} 는 다시 승인하면 안 된다"
        );
    }
    assert_eq!(after_timeout(None), AfterTimeout::NothingSent);
    assert_eq!(
        after_timeout(Some(&mk(ATTEMPT_FAILED))),
        AfterTimeout::NothingSent
    );
    assert_eq!(
        after_timeout(Some(&mk(ATTEMPT_SENDING))),
        AfterTimeout::StillSending
    );
    use AttemptStatus::*;
    let mut future = mk(ATTEMPT_FAILED);
    future.v = ATTEMPT_VERSION + 1;
    assert_eq!(attempt_status_for_wait(&future), Unknown);
    assert!(!attempt_allows_retry(Some(&future)));
    assert_eq!(after_timeout(Some(&future)), AfterTimeout::StillSending);
    for (state, status, expected) in [
        (ATTEMPT_DONE, "approved", Approved),
        (ATTEMPT_DONE, "rejected", Rejected),
        (ATTEMPT_DONE, "failed", Failed),
        (ATTEMPT_UNKNOWN, "unknown", Unknown),
        (ATTEMPT_FAILED, "failed", RetryableFailure),
        (ATTEMPT_SENDING, "", Sending),
        (ATTEMPT_HANDED, "", Handed),
    ] {
        let mut rec = mk(state);
        rec.status = status.into();
        assert_eq!(attempt_status_for_wait(&rec), expected);
        if matches!(expected, Approved | Rejected | Failed | Unknown) {
            assert_eq!(after_timeout(Some(&rec)), AfterTimeout::Finished);
            assert!(!attempt_allows_retry(Some(&rec)));
        }
    }
    for (state, status) in [
        ("weird", "approved"),
        ("", ""),
        (ATTEMPT_DONE, ""),
        (ATTEMPT_DONE, "new"),
    ] {
        let mut rec = mk(state);
        rec.status = status.into();
        assert_eq!(attempt_status_for_wait(&rec), Unknown);
        assert_eq!(after_timeout(Some(&rec)), AfterTimeout::StillSending);
        assert!(!attempt_allows_retry(Some(&rec)));
    }
    assert_eq!(
        after_timeout(Some(&mk(ATTEMPT_UNKNOWN))),
        AfterTimeout::Finished
    );
    let r: AttemptRecord = serde_json::from_str(
        r#"{"v":1,"id":"9","state":"sending","kind":"x402","chain_id":1,"started":1,"updated":1}"#,
    )
    .unwrap();
    assert_eq!(r.status, "");
    assert!(r.x402.is_none());
}

/// 시도 기록 읽기는 파일 없음과 손상(Err)을 구분한다.
#[test]
fn read_attempt_separates_missing_from_broken() {
    let d = std::env::temp_dir().join(format!(
        "kura-attempt-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(d.join(APPROVALS_DIR)).unwrap();
    assert_eq!(read_attempt_at(&d, "1789"), Ok(None));
    assert_eq!(approval::read_attempt_at(&d, "1789"), AttemptRead::Missing);
    let path = attempt_path(&d, "1789").unwrap();
    let record = |v, id| {
        serde_json::json!({
            "v": v, "id": id, "state": "failed", "kind": "transfer",
            "chain_id": 1, "started": 1, "updated": 1
        })
        .to_string()
    };
    for text in [
        "{".into(),
        r#"[1,"1789","failed","transfer",1,1,1]"#.into(),
        record(ATTEMPT_VERSION, "1790"),
        record(0, "1789"),
        record(ATTEMPT_VERSION + 1, "1789"),
    ] {
        fs::write(&path, text).unwrap();
        assert!(read_attempt_at(&d, "1789").is_err());
        assert_eq!(approval::read_attempt_at(&d, "1789"), AttemptRead::Broken);
    }
    fs::write(&path, record(1, "1789")).unwrap();
    let rec = read_attempt_at(&d, "1789").unwrap().unwrap();
    assert_eq!(
        approval::read_attempt_at(&d, "1789"),
        AttemptRead::Found(Box::new(rec))
    );
    let mut unknown = read_attempt_at(&d, "1789").unwrap().unwrap();
    unknown.state = ATTEMPT_UNKNOWN.into();
    unknown.status = "approved".into();
    fs::write(&path, serde_json::to_vec(&unknown).unwrap()).unwrap();
    assert_eq!(
        read_attempt_at(&d, "1789").unwrap().unwrap().status,
        "unknown"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 비정상 요청 id 거부, 임대 만료 및 보관 기간 경계를 검증한다.
#[test]
fn attempt_paths_refuse_odd_ids() {
    let d = Path::new("/h/.kura");
    assert_eq!(
        attempt_path(d, "1789").unwrap(),
        PathBuf::from("/h/.kura/approvals/1789.json")
    );
    assert_eq!(
        result_file_path(d, "1789"),
        Some(d.join("results/1789.json"))
    );
    for bad in ["", "../x", "a/b", "1.json", &"9".repeat(65)] {
        assert!(result_file_path(d, bad).is_none(), "{bad}");
        assert!(attempt_path(d, bad).is_none(), "{bad}");
    }
    assert!(
        !lease_lapsed(false, Some(10_000)),
        "옛 MCP 요청엔 임대 규칙이 없다"
    );
    assert!(
        !lease_lapsed(true, None),
        "수정 시각을 못 읽으면 끊겼다고 단정하지 않는다"
    );
    assert!(!lease_lapsed(true, Some(REQUEST_LEASE_SECS)));
    assert!(lease_lapsed(true, Some(REQUEST_LEASE_SECS + 1)));
    assert!(!attempt_prunable(APPROVAL_KEEP_SECS));
    assert!(attempt_prunable(APPROVAL_KEEP_SECS + 1));
}

#[test]
fn wallet_owner_canonicalizes_and_decodes_in_address_order() {
    let raw = " \t0X00112233445566778899AaBbCcDdEeFf01234567\n";
    let canonical = "0x00112233445566778899aabbccddeeff01234567";
    let owner = WalletOwner::parse(raw).unwrap();
    assert_eq!(owner.as_str(), canonical);
    assert_eq!(owner.to_string(), canonical);
    assert_eq!(owner, WalletOwner::parse(canonical).unwrap());
    assert_eq!(
        owner.as_bytes20(),
        [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff, 0x01, 0x23, 0x45, 0x67,
        ]
    );
    let json = serde_json::to_string(&owner).unwrap();
    assert_eq!(json, format!(r#""{canonical}""#));
    assert_eq!(serde_json::from_str::<WalletOwner>(&json).unwrap(), owner);
    assert_eq!(
        serde_json::from_value::<WalletOwner>(serde_json::json!(raw)).unwrap(),
        owner
    );
}

#[test]
fn wallet_owner_rejects_invalid_input_including_json() {
    for raw in [
        "",
        "   ",
        "0x",
        "00112233445566778899aabbccddeeff01234567",
        "0y00112233445566778899aabbccddeeff01234567",
        "0x00112233445566778899aabbccddeeff0123456",
        "0x00112233445566778899aabbccddeeff012345678",
        "0x00112233445566778899aabbccddeeff0123456g",
        "0x00112233445566778899aabbccddeeff012345é",
        " 0X0000000000000000000000000000000000000000 ",
    ] {
        assert!(WalletOwner::parse(raw).is_err(), "{raw:?}");
        assert!(serde_json::from_value::<WalletOwner>(serde_json::json!(raw)).is_err());
    }
    for json in ["null", "0", "[]", "{}"] {
        assert!(serde_json::from_str::<WalletOwner>(json).is_err());
    }
}

struct SlotDir(PathBuf);

impl SlotDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kura-slot-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for SlotDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn slot_preserves_lock_and_only_refreshes_its_own_request() {
    let tmp = SlotDir::new();
    let dir = &tmp.0;
    let lock = dir.join("payment_request.lock");
    let slot = PaymentSlot::try_acquire(dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(lock.metadata().unwrap().mode() & 0o777, 0o600);
    }
    assert_eq!(slot.request_path(), dir.join("payment_request.json"));
    assert_eq!(slot.read_raw().unwrap(), None);
    assert_eq!(slot.pending_id().unwrap(), None);
    assert!(!slot.touch_if_mine("A").unwrap());
    assert!(!slot.quarantine_if_corrupt("broken").unwrap());
    let prepared = dir.join("prepared");
    fs::write(&prepared, r#"{"id":"A"}"#).unwrap();
    slot.claim(&prepared).unwrap();
    let file = fs::File::options().write(true).open(&prepared).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    let modified = || slot.request_path().metadata().unwrap().modified().unwrap();
    assert_eq!(modified(), SystemTime::UNIX_EPOCH);
    assert_eq!(slot.pending_id().unwrap().as_deref(), Some("A"));
    assert_eq!(slot.read_raw().unwrap().as_deref(), Some(r#"{"id":"A"}"#));
    assert!(!slot.touch_if_mine("B").unwrap());
    assert_eq!(modified(), SystemTime::UNIX_EPOCH);
    assert!(slot.touch_if_mine("A").unwrap());
    assert!(modified() > SystemTime::UNIX_EPOCH);
    assert_eq!(modified(), file.metadata().unwrap().modified().unwrap());
    drop(slot);
    fs::write(&lock, "marker").unwrap();
    let next = PaymentSlot::acquire_timeout(dir, Duration::ZERO).unwrap();
    drop(next);
    assert_eq!(fs::read_to_string(lock).unwrap(), "marker");
}

#[test]
fn slot_keeps_corrupt_requests_until_rechecked() {
    let tmp = SlotDir::new();
    let slot = PaymentSlot::acquire(&tmp.0).unwrap();
    let path = slot.request_path();
    let broken = tmp.0.join("broken");
    for bytes in [
        b"{".as_slice(),
        b"{}",
        br#"{"id":""}"#,
        br#"{"id":42}"#,
        br#"["A"]"#,
        br#"{"id":"B","id":"A"}"#,
        b"\xff",
    ] {
        fs::write(&path, bytes).unwrap();
        assert_eq!(
            slot.pending_id().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(slot.remove_if_mine("A"), RemoveOutcome::IoError);
        assert_eq!(slot.remove_if_mine(""), RemoveOutcome::IoError);
        assert!(slot.touch_if_mine("A").is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        for name in ["payment_request.lock", "payment_request.json", "../outside"] {
            assert!(slot.quarantine_if_corrupt(name).is_err());
        }
        assert!(slot.quarantine_if_corrupt("broken").unwrap());
        assert!(!path.exists());
        assert_eq!(fs::read(&broken).unwrap(), bytes);
        fs::remove_file(&broken).unwrap();
    }
    fs::write(&path, "{").unwrap();
    assert!(slot.pending_id().is_err());
    drop(slot);
    let next = PaymentSlot::acquire(&tmp.0).unwrap();
    fs::write(&path, r#"{"id":"B"}"#).unwrap();
    assert!(!next.quarantine_if_corrupt("broken").unwrap());
    assert!(!broken.exists());
    assert_eq!(next.pending_id().unwrap().as_deref(), Some("B"));
}

#[test]
fn slot_io_errors_never_confirm_removal() {
    let tmp = SlotDir::new();
    let dir = &tmp.0;
    let path = dir.join("payment_request.json");
    fs::create_dir(&path).unwrap();
    let slot = PaymentSlot::acquire(dir).unwrap();
    assert_eq!(slot.remove_if_mine("A"), RemoveOutcome::IoError);
    assert!(slot.quarantine_if_corrupt("broken").is_err());
    assert!(path.is_dir());
    let missing = dir.join("missing");
    assert!(matches!(
        PaymentSlot::try_acquire(&missing),
        Err(SlotError::Io(_))
    ));
    assert_eq!(
        remove_request_if_mine(&missing.join("payment_request.json"), "A"),
        RemoveOutcome::IoError
    );
}

const CHILD_LIMIT: Duration = Duration::from_secs(10);

fn slot_process(dir: &Path, role: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::payment_slot_child", "--nocapture"])
        .env("KURA_SLOT_TEST_DIR", dir)
        .env("KURA_SLOT_TEST_ROLE", role)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn wait_for_marker(dir: &Path, role: &str, child: &mut Child) {
    let start = Instant::now();
    while !dir.join(role).exists() {
        assert!(child.try_wait().unwrap().is_none(), "{role}");
        assert!(start.elapsed() < CHILD_LIMIT, "{role}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn payment_slot_child() {
    let Some(dir) = std::env::var_os("KURA_SLOT_TEST_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let role = std::env::var("KURA_SLOT_TEST_ROLE").unwrap();
    let signal = || fs::write(dir.join(&role), []).unwrap();
    match role.as_str() {
        "remove" | "claim" => {
            assert!(matches!(
                PaymentSlot::try_acquire(&dir),
                Err(SlotError::Busy)
            ));
            let start = Instant::now();
            let timeout = Duration::from_millis(15);
            assert!(matches!(
                PaymentSlot::acquire_timeout(&dir, timeout),
                Err(SlotError::Busy)
            ));
            assert!(start.elapsed() >= timeout);
            signal();
            if role == "remove" {
                let slot = PaymentSlot::acquire(&dir).unwrap();
                assert_eq!(slot.remove_if_mine("A"), RemoveOutcome::OtherRequest);
            } else {
                let slot = PaymentSlot::acquire_timeout(&dir, CHILD_LIMIT).unwrap();
                assert_eq!(
                    slot.claim(&dir.join("C.tmp")).unwrap_err().kind(),
                    ErrorKind::AlreadyExists
                );
            }
        }
        "hold" => {
            let _slot = PaymentSlot::acquire(&dir).unwrap();
            signal();
            std::thread::sleep(CHILD_LIMIT);
            panic!("잠금 보유 프로세스가 종료되지 않음");
        }
        "recover" => {
            let _slot = PaymentSlot::try_acquire(&dir).unwrap();
            signal();
        }
        _ => panic!("{role}"),
    }
}

#[test]
fn competing_processes_preserve_the_pending_request() {
    let tmp = SlotDir::new();
    let dir = &tmp.0;
    let slot = PaymentSlot::acquire(dir).unwrap();
    let path = slot.request_path();
    let contents = r#"{"id":"B","to":"0x1"}"#;
    fs::write(dir.join("B.tmp"), contents).unwrap();
    slot.claim(&dir.join("B.tmp")).unwrap();
    fs::remove_file(dir.join("B.tmp")).unwrap();
    fs::write(dir.join("C.tmp"), r#"{"id":"C"}"#).unwrap();
    let original = fs::File::options().write(true).open(&path).unwrap();
    original.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    let before = original.metadata().unwrap();
    let check = || {
        let after = path.metadata().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(before.ino(), after.ino());
        }
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    };
    let mut a = slot_process(dir, "remove");
    let mut c = slot_process(dir, "claim");
    // 두 프로세스가 실제로 잠금 경합을 확인한 뒤에만 B가 잠금을 푼다.
    wait_for_marker(dir, "remove", &mut a);
    wait_for_marker(dir, "claim", &mut c);
    check();
    drop(slot);
    assert!(a.wait().unwrap().success());
    assert!(c.wait().unwrap().success());
    check();
}

#[test]
fn killed_process_releases_the_same_lock() {
    let tmp = SlotDir::new();
    let dir = &tmp.0;
    let mut holder = slot_process(dir, "hold");
    wait_for_marker(dir, "hold", &mut holder);
    assert!(matches!(
        PaymentSlot::try_acquire(dir),
        Err(SlotError::Busy)
    ));
    let lock = dir.join("payment_request.lock");
    let original = fs::File::open(&lock).unwrap();
    holder.kill().unwrap();
    assert!(!holder.wait().unwrap().success());
    assert!(slot_process(dir, "recover").wait().unwrap().success());
    assert!(dir.join("recover").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            original.metadata().unwrap().ino(),
            lock.metadata().unwrap().ino()
        );
    }
    drop(original);
}
