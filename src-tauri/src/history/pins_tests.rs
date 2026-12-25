use super::*;
use crate::store::test_dir;

const ORIGIN: &str = "https://shop.example";
const OTHER_ORIGIN: &str = "https://other.example";
const A: &str = "0x1111111111111111111111111111111111111111";
const B: &str = "0x2222222222222222222222222222222222222222";

fn owner() -> WalletOwner {
    WalletOwner::parse("0x3333333333333333333333333333333333333333").unwrap()
}

fn chain() -> u64 {
    crate::chain::active_chain().chain_id
}

#[test]
fn pins_keep_the_first_record_per_address_and_owner() {
    let _dir = test_dir::use_temp("pins-basic");
    let empty = known(chain(), &owner(), ORIGIN).unwrap();
    assert!(empty.known.is_empty() && !empty.incomplete);
    remember(chain(), &owner(), ORIGIN, A, "r1").unwrap();
    remember(chain(), &owner(), ORIGIN, A, "r2").unwrap();
    remember(chain(), &owner(), ORIGIN, B, "r3").unwrap();
    let pins = known(chain(), &owner(), ORIGIN).unwrap();
    assert!(!pins.incomplete);
    assert_eq!(pins.known.get(A).map(String::as_str), Some("r1"));
    assert_eq!(pins.known.get(B).map(String::as_str), Some("r3"));
    let other = WalletOwner::parse(A).unwrap();
    assert!(known(chain(), &other, ORIGIN).unwrap().known.is_empty());
    assert!(remember(chain(), &owner(), "https://shop.example/x", A, "r4").is_err());
}

#[test]
fn deleting_or_editing_the_list_keeps_unconfirmed_origins_incomplete() {
    let _dir = test_dir::use_temp("pins-tamper");
    remember(chain(), &owner(), ORIGIN, A, "r1").unwrap();
    let file = path(chain()).unwrap();
    let raw = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, raw.replace(&A[2..], &B[2..])).unwrap();
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    std::fs::remove_file(&file).unwrap();
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    // 무관한 다른 판매자에 1회 결제해도 기존 미확인 판매자는 incomplete로 남아 확인 불가를 유지한다.
    remember(chain(), &owner(), OTHER_ORIGIN, B, "r2").unwrap();
    let confirmed = known(chain(), &owner(), OTHER_ORIGIN).unwrap();
    assert!(!confirmed.incomplete);
    assert_eq!(confirmed.known.keys().collect::<Vec<_>>(), vec![B]);
    let missing = known(chain(), &owner(), ORIGIN).unwrap();
    assert!(missing.known.is_empty() && missing.incomplete);
    // 사용자가 직접 확인한 뒤에는 그 판매자도 정상 보호로 돌아온다.
    remember(chain(), &owner(), ORIGIN, A, "r3").unwrap();
    let restored = known(chain(), &owner(), ORIGIN).unwrap();
    assert!(!restored.incomplete);
    assert_eq!(restored.known.keys().collect::<Vec<_>>(), vec![A]);
}

#[test]
fn unanchored_preplanted_file_is_never_trusted_or_sealed_and_keychain_errors_fail_closed() {
    let _dir = test_dir::use_temp("pins-unanchored");
    let forged =
        serde_json::json!({ "v": 1, "by_owner": { owner().as_str(): { ORIGIN: { B: "r0" } } } });
    std::fs::write(path(chain()).unwrap(), forged.to_string()).unwrap();
    // 기준점 없는 신규 파일은 신뢰하지 않는다.
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    // 다른 판매자 결제 때 위조 주소를 이어받아 봉인하지 않는다.
    remember(chain(), &owner(), OTHER_ORIGIN, A, "r1").unwrap();
    let check = known(chain(), &owner(), ORIGIN).unwrap();
    assert!(check.known.is_empty() && check.incomplete);
    crate::secure_store::set_failing(true);
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    assert!(remember(chain(), &owner(), ORIGIN, B, "r2").is_err());
    crate::secure_store::set_failing(false);
}

#[test]
fn a_changed_pay_to_is_still_flagged_after_history_is_gone_or_corrupted() {
    use crate::history::corpus::GuardScope;
    use crate::ipc::risk::{assess, Risk, UnverifiedField};
    const ROOT: &str = "0x1111111111111111111111111111111111111111";
    let dir = test_dir::use_temp("pins-assess");
    crate::store::write_json(
        dir.0.join("wallet.enc"),
        &serde_json::json!({ "version":3, "address":ROOT, "salt":"", "nonce":"", "ciphertext":"" }),
    )
    .unwrap();
    let scope = GuardScope::active().unwrap();
    remember(scope.chain_id, &scope.root_owner, ORIGIN, A, "r1").unwrap();
    let req: crate::ipc::PaymentRequest = serde_json::from_value(serde_json::json!({
        "id":"abc123", "kind":"x402", "chain_id":scope.chain_id, "from":ROOT,
        "to":B, "token":"USDC", "amount":"0.09", "resource":"https://shop.example/pay",
        "memo":"", "created":crate::store::now_secs(), "result_protocol":2,
        "taint_checked":true, "tainted_from":""
    }))
    .unwrap();
    let now = crate::store::now_secs();
    // history.json에 깨진 주소 행이 있어도 pins 조회는 건너뛰지 않고 PayToChanged와 Unverified를 함께 알린다.
    let history_path = dir
        .0
        .join(crate::policy::chain_file_name(scope.chain_id, "history"));
    std::fs::write(
        &history_path,
        serde_json::json!([{
            "id": "bad1", "ts": now, "from": ROOT, "spend_owner": ROOT,
            "token": "USDC", "to": "not-an-address", "amount": "1",
            "status": "signed", "detail": "0x01", "origin": ORIGIN, "target_hash": "a".repeat(64)
        }])
        .to_string(),
    )
    .unwrap();
    let report = assess(&req, &scope, now);
    assert!(report
        .risks
        .iter()
        .any(|r| matches!(r, Risk::PayToChanged { known, .. } if known == &vec![A.to_string()])));
    assert!(report.risks.contains(&Risk::Unverified {
        what: UnverifiedField::History
    }));
    let _ = std::fs::remove_file(&history_path);
    std::fs::remove_file(path(scope.chain_id).unwrap()).unwrap();
    assert!(assess(&req, &scope, now).risks.contains(&Risk::Unverified {
        what: UnverifiedField::History
    }));
}

#[cfg(unix)]
#[test]
fn unreadable_pins_file_blocks_known_and_recovers_on_remember() {
    use std::os::unix::fs::PermissionsExt;
    let _dir = test_dir::use_temp("pins-chmod");
    remember(chain(), &owner(), ORIGIN, A, "r1").unwrap();
    let file = path(chain()).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    remember(chain(), &owner(), OTHER_ORIGIN, B, "r2").unwrap();
    let confirmed = known(chain(), &owner(), OTHER_ORIGIN).unwrap();
    assert_eq!(confirmed.known.get(B).map(String::as_str), Some("r2"));
    assert!(known(chain(), &owner(), ORIGIN).unwrap().incomplete);
}

#[tokio::test]
async fn deleting_both_pins_and_checkpoint_is_caught_when_signed_history_exists() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("pins-wipe-both");
    crate::wallet::fixture_wallet();
    let owner = crate::wallet::identity::current_root_owner().unwrap();
    let chain_id = chain();
    let res = crate::limits::ledger::Reservation {
        id: "r-pin-1".into(),
        owner: owner.clone(),
        chain_id,
        day: crate::store::current_day(),
        is_usdc: true,
        amount: alloy::primitives::U256::from(1_000_000u64),
        auto: false,
    };
    let hash = "a".repeat(64);
    crate::history::log_signed_with_target(
        owner.as_str(),
        "USDC",
        A,
        "1",
        "0x01",
        &res,
        Some((ORIGIN, &hash)),
    )
    .unwrap();
    assert_eq!(
        known(chain_id, &owner, ORIGIN).unwrap().known.keys().collect::<Vec<_>>(),
        vec![A]
    );
    // 첫 x402 결제 직후 자기 결제를 삭제 잔여 내역으로 오인해 incomplete가 켜지지 않는다.
    let other_before = known(chain_id, &owner, OTHER_ORIGIN).unwrap();
    assert!(other_before.known.is_empty() && !other_before.incomplete);

    let file = path(chain_id).unwrap();
    let acct = format!("file-head:v2:{}", crate::policy::chain_file_name(chain_id, "pins"));
    std::fs::remove_file(&file).unwrap();
    crate::secure_store::delete_legacy(&acct);
    crate::integrity::clear_cache();

    assert!(known(chain_id, &owner, ORIGIN).is_err());
    remember(chain_id, &owner, OTHER_ORIGIN, B, "r-pin-2").unwrap();
    let restored = known(chain_id, &owner, ORIGIN).unwrap();
    assert_eq!(restored.known.keys().collect::<Vec<_>>(), vec![A]);
    assert!(!restored.incomplete);
}
