// 지갑 상태·메타데이터 파싱·내역 마스킹 단위 테스트.

use super::*;

/// RPC 체인 ID가 대상 체인과 다르면 에러를 반환한다.
#[test]
fn balance_refuses_other_chain_rpc() {
    assert!(rpc_chain_matches(84_532, 84_532).is_ok());
    assert!(rpc_chain_matches(8453, 8453).is_ok());
    assert!(rpc_chain_matches(8453, 84_532).is_err());
    assert!(rpc_chain_matches(1, 8453).is_err());
}

/// `EncMeta`는 `wallet.enc`에서 공개 필드만 역직렬화하고 암호문 필드는 무시한다.
#[test]
fn enc_meta_reads_address_and_ignores_secrets() {
    let json = r#"{
        "version": 2,
        "address": "0x8b7ba5077d261739f5FeBB31B10167671e590161",
        "salt": "c2FsdA==",
        "nonce": "bm9uY2U=",
        "ciphertext": "c2VjcmV0LW1uZW1vbmlj",
        "backed_up": true
    }"#;
    let m: EncMeta = serde_json::from_str(json).unwrap();
    assert_eq!(m.address, "0x8b7ba5077d261739f5FeBB31B10167671e590161");
    assert!(m.backed_up);
}

/// `EncMeta` 역직렬화와 계정 목록 정규화·활성 계정 폴백을 검증한다.
#[test]
fn enc_meta_accounts_normalize_like_gui() {
    let legacy: EncMeta = serde_json::from_str(
        r#"{"version":3,"address":"0xAbc","salt":"x","nonce":"y","ciphertext":"z"}"#,
    )
    .unwrap();
    assert_eq!(legacy.accounts().len(), 1);
    assert_eq!(legacy.active_account().address, "0xAbc");

    let m: EncMeta = serde_json::from_str(
        r#"{"version":3,"address":"0xZero","salt":"x","nonce":"y","ciphertext":"z",
            "accounts":[{"index":2,"address":"0xTwo","label":"AI"},{"index":0,"address":"0xStale"}],
            "active":2}"#,
    )
    .unwrap();
    let list = m.accounts();
    assert_eq!(list.iter().map(|a| a.index).collect::<Vec<_>>(), vec![0, 2]);
    assert_eq!(list[0].address, "0xZero");
    assert_eq!(m.active_account(), list[1]);
    let mut gone = m;
    gone.active = 9;
    assert_eq!(gone.active_account().index, 0);
}

/// 지갑 부재·손상·빈 주소에서는 빈 소유자 폴백 없이 오류를 반환하고,
/// 평문/암호화 지갑 모두 활성 계정 주소로만 내역을 필터링한다.
#[test]
fn read_history_requires_verified_owner_and_filters_by_account() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-hist-owner-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let cf = |name: &str| format!("{name}.json");

    // 이전 지갑 내역이 남아 있어도 지갑 파일이 없으면 조회를 거절한다(빈 소유자 누출 방지).
    fs::write(
        dir.join("history.json"),
        r#"[
          {"ts":1,"token":"USDC","to":"0xto","amount":"1","status":"sent","detail":"0x1","from":"0xOLD"},
          {"ts":2,"token":"USDC","to":"0xto","amount":"2","status":"sent","detail":"0x2","from":"0xLEGACY"}
        ]"#,
    )
    .unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 구 평문 지갑(wallet.json)은 명시적 주소로만 필터링한다.
    fs::write(dir.join("wallet.json"), r#"{"address":"0xLEGACY"}"#).unwrap();
    let legacy_list = read_history_in(&dir, cf, 20).unwrap();
    assert_eq!(legacy_list.len(), 1);
    assert_eq!(legacy_list[0].amount, "2");

    // 빈 주소 지갑은 거절한다.
    fs::write(dir.join("wallet.json"), r#"{"address":"   "}"#).unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 손상된 wallet.enc 는 평문 지갑이나 계정 0으로 폴백하지 않고 거절한다.
    fs::write(dir.join("wallet.enc"), "{broken").unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 정상 wallet.enc 의 활성 계정(인덱스 2)만 해당 파일과 주소로 조회한다.
    fs::write(
        dir.join("wallet.enc"),
        r#"{"address":"0xA0","active":2,"accounts":[{"index":0,"address":"0xA0","label":""},{"index":2,"address":"0xA2","label":""}]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("history-a2.json"),
        r#"[
          {"ts":3,"token":"USDC","to":"0xto","amount":"3","status":"sent","detail":"0x3","from":"0xA0"},
          {"ts":4,"token":"USDC","to":"0xto","amount":"4","status":"sent","detail":"0x4","from":"0xA2"}
        ]"#,
    )
    .unwrap();
    let enc_list = read_history_in(&dir, cf, 20).unwrap();
    assert_eq!(enc_list.len(), 1);
    assert_eq!(enc_list[0].amount, "4");

    let _ = fs::remove_dir_all(&dir);
}

/// `backed_up`이 없는 구버전 `wallet.enc`는 기본값 `false`로 로드된다.
#[test]
fn enc_meta_defaults_backed_up_false() {
    let json = r#"{"version":2,"address":"0xabc","salt":"x","nonce":"y","ciphertext":"z"}"#;
    let m: EncMeta = serde_json::from_str(json).unwrap();
    assert!(!m.backed_up);
}

/// 평문 지갑 역직렬화 시 니모닉 필드를 무시하고 주소만 읽는다.
#[test]
fn legacy_meta_reads_only_address() {
    let json = r#"{"mnemonic":"word1 word2 ...","address":"0xdef"}"#;
    let m: LegacyMeta = serde_json::from_str(json).unwrap();
    assert_eq!(m.address, "0xdef");
}

/// 내역 `detail`의 URL과 API 키가 `[RPC]`로 마스킹되는지 검증한다.
#[test]
fn read_history_redacts_detail() {
    let e = HistoryEntry {
        ts: 1,
        token: "ETH".into(),
        to: "0xabc".into(),
        amount: "0".into(),
        status: "failed".into(),
        detail: "RPC 연결 실패: https://base.alchemy.com/v2/LEAKEDKEY".into(),
        settle_tx: String::new(),
        ..Default::default()
    };
    let red = redact_urls(&e.detail);
    assert!(!red.contains("LEAKEDKEY"), "{red}");
    assert_eq!(red, "RPC 연결 실패: [RPC]");
}
