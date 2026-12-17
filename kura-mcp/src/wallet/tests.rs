// 지갑 상태·메타데이터 파싱·내역 마스킹 단위 테스트.

use super::*;
use alloy::{
    hex,
    signers::{local::PrivateKeySigner, SignerSync},
};
use kura_shared::{wallet_accounts_sign_message, WalletOwner};
use serde_json::{json, Value};

pub(crate) const SUB: &str = "0x2222222222222222222222222222222222222222";

pub(crate) fn signed_wallet() -> Value {
    let root = PrivateKeySigner::random();
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let id = [7u8; 16];
    let accounts = [
        (0, owner.as_bytes20()),
        (2, WalletOwner::parse(SUB).unwrap().as_bytes20()),
    ];
    let msg = wallet_accounts_sign_message(&owner, &id, &accounts);
    let sig = root.sign_message_sync(&msg).unwrap();
    json!({
        "version": 4, "address": owner, "wallet_id": hex::encode_prefixed(id),
        "active": 2, "accounts": [{"index": 2, "address": SUB}],
        "accounts_sig": hex::encode_prefixed(sig.as_bytes())
    })
}

#[test]
fn signed_accounts_bind_wallet_and_addresses_but_allow_switch_and_rename() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("wallet.enc");
    let read = |value: &Value| {
        fs::write(&path, value.to_string()).unwrap();
        read_enc_meta(&path)
    };
    let mut wallet = signed_wallet();
    assert_eq!(read(&wallet).unwrap().active.address, SUB);
    wallet["accounts"][0]["label"] = json!("Renamed");
    wallet["active"] = json!(0);
    assert_eq!(read(&wallet).unwrap().accounts[1].label, "Renamed");
    for active in [0, 2] {
        wallet["active"] = json!(active);
        let mut bad = wallet.clone();
        bad["accounts"][0]["address"] = json!(hex::encode_prefixed([3u8; 20]));
        assert!(read(&bad).is_err());
        assert!(active_history_account_in(&dir).is_err());
        for (key, value) in [
            ("accounts_sig", Value::Null),
            ("wallet_id", json!(hex::encode_prefixed([8u8; 16]))),
            ("address", json!(SUB)),
        ] {
            let mut bad = wallet.clone();
            bad[key] = value;
            assert!(read(&bad).is_err());
        }
    }
    wallet["version"] = json!(3);
    wallet["accounts_sig"] = Value::Null;
    wallet["wallet_id"] = Value::Null;
    assert!(read(&wallet).is_err());
    wallet["active"] = json!(0);
    assert_eq!(read(&wallet).unwrap().accounts.len(), 1);
    assert!(read(&json!({"address":SUB, "active":2})).is_err());
    assert!(read(&json!({"address":SUB})).is_ok());
    assert!(read(&json!({"version":4,"address":SUB})).is_ok());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn account_signature_requires_legacy_v_and_low_s() {
    let mut wallet = signed_wallet();
    let raw = hex::decode_to_array::<_, 65>(wallet["accounts_sig"].as_str().unwrap()).unwrap();
    let mut parity = raw;
    parity[64] -= 27;
    let mut high = raw;
    let order = U256::from_str_radix(
        "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141",
        16,
    )
    .unwrap();
    let s = U256::from_be_slice(&raw[32..64]);
    high[32..64].copy_from_slice(&(order - s).to_be_bytes::<32>());
    high[64] = 55 - raw[64];
    for invalid in [parity, high] {
        wallet["accounts_sig"] = json!(hex::encode_prefixed(invalid));
        let meta: EncMeta = serde_json::from_value(wallet.clone()).unwrap();
        assert!(meta.verified_accounts().is_err());
    }
}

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

/// 계정 0은 최상위 주소를 사용하고 목록에 없는 활성 인덱스는 거부한다.
#[test]
fn enc_meta_accounts_normalize_like_gui() {
    let legacy: EncMeta = serde_json::from_str(
        r#"{"version":3,"address":"0xAbc","salt":"x","nonce":"y","ciphertext":"z"}"#,
    )
    .unwrap();
    let list = legacy.verified_accounts().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].address, "0xAbc");

    let mut m: EncMeta = serde_json::from_value(signed_wallet()).unwrap();
    m.accounts.push(Account {
        index: 0,
        address: "0xStale".into(),
        label: "Root".into(),
    });
    let list = m.verified_accounts().unwrap();
    assert_eq!(list.iter().map(|a| a.index).collect::<Vec<_>>(), vec![0, 2]);
    assert_eq!(list[0].address, m.address);
    assert_eq!(list[0].label, "Root");
    m.active = 9;
    assert!(m.verified_accounts().is_err());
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
    let wallet = signed_wallet();
    fs::write(dir.join("wallet.enc"), wallet.to_string()).unwrap();
    let history = json!([
        {"ts":3,"token":"USDC","to":"0xto","amount":"3","status":"sent","detail":"0x3","from":wallet["address"]},
        {"ts":4,"token":"USDC","to":"0xto","amount":"4","status":"sent","detail":"0x4","from":SUB}
    ]);
    fs::write(dir.join("history-a2.json"), history.to_string()).unwrap();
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
