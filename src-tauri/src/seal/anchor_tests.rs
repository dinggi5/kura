use super::{anchor, commands::*, diff::SealState, gate, model::SealV1, snapshot, storage};
use crate::{finance, policy::WalletOwner, store::test_dir, wallet};
use std::{fs, path::Path};

const FILES: [&str; 5] = [
    "wallet.enc",
    "settings.json",
    "trusted.json",
    "trusted-8453.json",
    "seal.json",
];

fn owner() -> WalletOwner {
    WalletOwner::parse("0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266").unwrap()
}

fn digest() -> String {
    seal_check().digest.unwrap()
}

fn read_record() -> SealV1 {
    SealV1::decode(&fs::read(crate::store::data_dir().unwrap().join("seal.json")).unwrap())
        .unwrap()
}

fn backup(dir: &Path) -> Vec<(&'static str, Option<Vec<u8>>)> {
    FILES.map(|f| (f, fs::read(dir.join(f)).ok())).to_vec()
}

fn put_back(dir: &Path, files: &[(&str, Option<Vec<u8>>)]) {
    for (name, bytes) in files {
        match bytes {
            Some(b) => fs::write(dir.join(name), b).unwrap(),
            None => {
                let _ = fs::remove_file(dir.join(name));
            }
        }
    }
}

fn restart() {
    storage::forget_runtime();
    anchor::forget_cache();
    finance::FINANCE_GATE.set_seal_blocked(false);
}

/// 자율 결제 한도를 켜고 비밀번호로 새 봉인을 받는다.
fn enable_autopay() {
    let mut s = crate::settings::read_settings();
    s.auto_approve_usdc = "1".into();
    s.limits_by_chain
        .insert(s.chain_id.to_string(), s.top_limits());
    snapshot::write_settings(&s).unwrap();
    assert_eq!(seal_check().state, SealState::Changed);
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
}

fn verify() -> Result<gate::VerifiedPolicy, String> {
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    gate::VerifiedPolicy::verify(&keys)
}

#[test]
fn restart_does_not_accept_an_older_signed_copy() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-rollback");
    wallet::fixture_wallet();
    let before = backup(&dir.0);
    enable_autopay();
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();

    put_back(&dir.0, &before);
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Rollback);
    assert!(check.blocked && !check.can_restore && check.can_accept);
    assert!(finance::FINANCE_GATE.seal_blocked());
    assert!(verify().is_err());

    // 명시적 재승인만 새 기준을 만든다.
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();
}

#[test]
fn restart_rejects_a_competing_record_with_the_same_sequence() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("anchor-fork");
    wallet::fixture_wallet();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let mut record = read_record();
    record.snapshot.settings.notify_auto = !record.snapshot.settings.notify_auto;
    let fork = SealV1::sign(record.snapshot, record.wallet_id.0, record.seq, &keys.seal).unwrap();
    storage::save(&fork).unwrap();
    restart();
    assert_eq!(seal_check().state, SealState::Rollback);
}

#[test]
fn newer_record_than_the_anchor_is_accepted_and_advances_it() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-advance");
    wallet::fixture_wallet();
    let first = backup(&dir.0);
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    // 봉인은 썼지만 키체인 기록이 따라오지 못한 상황.
    let record = read_record();
    let next = SealV1::sign(
        record.snapshot,
        record.wallet_id.0,
        record.seq + 1,
        &keys.seal,
    )
    .unwrap();
    storage::save(&next).unwrap();
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();
    put_back(&dir.0, &first);
    restart();
    assert_eq!(seal_check().state, SealState::Rollback);
}

#[test]
fn missing_anchor_requires_reapproval_only_with_autonomy() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("anchor-missing");
    wallet::fixture_wallet();

    // 자율 권한이 없으면 첫 비밀번호 확인에서 기준을 만든다.
    anchor::erase(&owner());
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);

    enable_autopay();
    anchor::erase(&owner());
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && check.can_accept && !check.can_restore);
    assert!(check.items.iter().all(|i| i.before.is_none()));
    assert!(check
        .items
        .iter()
        .any(|i| i.field == "auto_approve_usdc" && i.after.as_deref() == Some("1")));
    assert!(verify().is_err());
    assert!(finance::FINANCE_GATE.seal_blocked());

    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();
}

#[test]
fn legacy_wallet_downgrade_is_a_rollback_once_anchored() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-downgrade");
    wallet::fixture_wallet();
    let mut w: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.0.join("wallet.enc")).unwrap()).unwrap();
    w["version"] = 3.into();
    w.as_object_mut().unwrap().remove("wallet_id");
    fs::write(dir.0.join("wallet.enc"), serde_json::to_vec(&w).unwrap()).unwrap();
    fs::remove_file(dir.0.join("seal.json")).unwrap();
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Rollback);
    assert!(check.blocked);

    anchor::erase(&owner());
    restart();
    assert_eq!(seal_check().state, SealState::Uninitialized);
}

#[test]
fn missing_anchor_quarantines_seal_with_trusted_sellers_even_when_autopay_is_zero() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-trusted-sellers");
    wallet::fixture_wallet();
    let owner = owner();
    let chain_id = crate::settings::read_settings().chain_id;
    let seller = crate::policy::TrustedSeller::normalize(
        "https://api.example",
        "0x1111111111111111111111111111111111111111",
    )
    .unwrap();
    let trusted_path = dir.0.join(crate::policy::chain_file_name(chain_id, "trusted"));
    let payload = serde_json::json!({
        "v": 2,
        "by_owner": {},
        "sellers_by_owner": { owner.as_str(): [seller] }
    });
    fs::write(&trusted_path, serde_json::to_vec(&payload).unwrap()).unwrap();
    assert_eq!(seal_check().state, SealState::Changed);
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );

    anchor::erase(&owner);
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && check.can_accept);

    // 송금 신뢰 주소만 있는 봉인도 앵커가 사라지면 Unanchored로 격리된다.
    let addr_payload = serde_json::json!({
        "v": 2,
        "by_owner": { owner.as_str(): ["0x1111111111111111111111111111111111111111"] }
    });
    fs::write(&trusted_path, serde_json::to_vec(&addr_payload).unwrap()).unwrap();
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    anchor::erase(&owner);
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && check.can_accept);
}
