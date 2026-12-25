use super::*;
use crate::store::test_dir;
use alloy::primitives::hex;

fn owner() -> WalletOwner {
    WalletOwner::parse("0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266").unwrap()
}

fn mac_hex(key: &[u8], msg: &[u8]) -> String {
    hex::encode(hmac_sha256(key, msg))
}

#[test]
fn hmac_matches_rfc4231_vectors() {
    assert_eq!(
        mac_hex(&[0x0b; 20], b"Hi There"),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        mac_hex(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        mac_hex(&[0xaa; 20], &[0xdd; 50]),
        "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"
    );
    // 블록보다 긴 키는 해시해서 쓴다(RFC 4231 6번).
    assert_eq!(
        mac_hex(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn constant_time_compare_detects_any_byte() {
    let a = [7u8; 32];
    assert!(ct_eq(&a, &a));
    for i in [0, 15, 31] {
        let mut b = a;
        b[i] ^= 1;
        assert!(!ct_eq(&a, &b));
    }
}

#[test]
fn key_is_created_once_and_reused_for_the_same_commit() {
    let _dir = test_dir::use_temp("cp-key-reuse");
    let (commit, key) = ensure_for_anchor(&owner(), None).unwrap();
    assert_ne!(*key, [0u8; 32]);
    assert_eq!(commit, key_commit(&key));
    let (again, same) = ensure_for_anchor(&owner(), Some(&commit)).unwrap();
    assert_eq!((again, *same), (commit, *key));
    clear_cache();
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Valid(k) if *k == *key
    ));
}

#[test]
fn a_replaced_or_deleted_key_is_refused() {
    let _dir = test_dir::use_temp("cp-key-forged");
    let (commit, _) = ensure_for_anchor(&owner(), None).unwrap();
    let acct = account(&owner());
    secure_store::plant_legacy(&acct, &[9u8; 32]);
    clear_cache();
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Mismatch
    ));
    secure_store::plant_legacy(&acct, b"short");
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Mismatch
    ));
    secure_store::delete_legacy(&acct);
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Missing
    ));
    // 검증되지 않은 키는 재사용하지 않고 새 키로 바꾼다.
    let (fresh, _) = ensure_for_anchor(&owner(), Some(&commit)).unwrap();
    assert_ne!(fresh, commit);
}

#[test]
fn keychain_errors_are_not_mistaken_for_a_missing_key() {
    let _dir = test_dir::use_temp("cp-key-fail");
    let (commit, _) = ensure_for_anchor(&owner(), None).unwrap();
    secure_store::set_failing(true);
    assert!(load_verified(&owner(), &commit).is_err());
    assert!(ensure_for_anchor(&owner(), Some(&commit)).is_err());
    secure_store::set_failing(false);
    invalidate_failed(&owner());
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Valid(_)
    ));
}

#[test]
fn protected_keychain_takes_over_a_legacy_key() {
    let _dir = test_dir::use_temp("cp-key-promote");
    let (commit, key) = ensure_for_anchor(&owner(), None).unwrap();
    let acct = account(&owner());
    assert_eq!(secure_store::get_legacy_raw(&acct).as_deref(), Some(&key[..]));
    secure_store::set_protected_mode(true);
    clear_cache();
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Valid(_)
    ));
    assert_eq!(secure_store::get_protected_raw(&acct).as_deref(), Some(&key[..]));
    assert_eq!(secure_store::get_legacy_raw(&acct), None);
    // 로그인 키체인에 심은 가짜 키나 삭제는 보호 키체인의 키를 가리지 못한다.
    secure_store::plant_legacy(&acct, &[9u8; 32]);
    clear_cache();
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Valid(k) if *k == *key
    ));
    secure_store::delete_legacy(&acct);
    clear_cache();
    assert!(matches!(
        load_verified(&owner(), &commit).unwrap(),
        KeyState::Valid(_)
    ));
    secure_store::set_protected_mode(false);
}
