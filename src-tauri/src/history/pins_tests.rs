use super::*;
use crate::store::test_dir;

const ORIGIN: &str = "https://shop.example";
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
    assert!(known(chain(), &owner(), ORIGIN).unwrap().is_empty());
    remember(chain(), &owner(), ORIGIN, A, "r1").unwrap();
    remember(chain(), &owner(), ORIGIN, A, "r2").unwrap();
    remember(chain(), &owner(), ORIGIN, B, "r3").unwrap();
    let pins = known(chain(), &owner(), ORIGIN).unwrap();
    assert_eq!(pins.get(A).map(String::as_str), Some("r1"));
    assert_eq!(pins.get(B).map(String::as_str), Some("r3"));
    let other = WalletOwner::parse(A).unwrap();
    assert!(known(chain(), &other, ORIGIN).unwrap().is_empty());
    assert!(remember(chain(), &owner(), "https://shop.example/x", A, "r4").is_err());
}

#[test]
fn deleting_or_editing_the_list_is_reported_not_trusted() {
    let _dir = test_dir::use_temp("pins-tamper");
    remember(chain(), &owner(), ORIGIN, A, "r1").unwrap();
    let file = path(chain()).unwrap();
    let raw = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, raw.replace(&A[2..], &B[2..])).unwrap();
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    std::fs::remove_file(&file).unwrap();
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    // 다음 결제가 새 목록을 기준점과 함께 세운다. 바깥에서 넣은 주소는 이어받지 않는다.
    remember(chain(), &owner(), ORIGIN, A, "r2").unwrap();
    let pins = known(chain(), &owner(), ORIGIN).unwrap();
    assert_eq!(pins.keys().collect::<Vec<_>>(), vec![A]);
}

#[test]
fn lists_from_before_anchoring_are_read_and_keychain_errors_fail_closed() {
    let _dir = test_dir::use_temp("pins-legacy");
    let body = serde_json::json!({ "v": 1, "by_owner": { owner().as_str(): { ORIGIN: { A: "r0" } } } });
    std::fs::write(path(chain()).unwrap(), body.to_string()).unwrap();
    assert_eq!(known(chain(), &owner(), ORIGIN).unwrap().len(), 1);
    crate::secure_store::set_failing(true);
    assert!(known(chain(), &owner(), ORIGIN).is_err());
    assert!(remember(chain(), &owner(), ORIGIN, B, "r1").is_err());
    crate::secure_store::set_failing(false);
}

#[test]
fn a_changed_pay_to_is_still_flagged_after_the_history_is_gone() {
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
    assert!(assess(&req, &scope, now)
        .risks
        .iter()
        .any(|r| matches!(r, Risk::PayToChanged { known, .. } if known == &vec![A.to_string()])));
    std::fs::remove_file(path(scope.chain_id).unwrap()).unwrap();
    assert!(assess(&req, &scope, now).risks.contains(&Risk::Unverified {
        what: UnverifiedField::History
    }));
}
