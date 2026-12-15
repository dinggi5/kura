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

/// `wallet.enc`가 없을 때만 계정 0으로 폴백하고 파일 오류는 에러로 유지한다.
#[test]
fn history_account_index_falls_back_to_zero_only_without_enc() {
    let broken = || Err::<Account, String>("broken".into());
    assert_eq!(history_account_index(false, broken), Ok(0));
    assert!(history_account_index(true, broken).is_err());
    let active = || {
        Ok(Account {
            index: 2,
            address: "0xabc".into(),
            label: String::new(),
        })
    };
    assert_eq!(history_account_index(true, active), Ok(2));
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
