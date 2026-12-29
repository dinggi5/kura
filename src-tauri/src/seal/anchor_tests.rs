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
    s.auto_daily_usdc = "1".into();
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

fn legacy_v1_bytes(record: &SealV1) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "v": 1,
        "wallet_id": record.wallet_id,
        "seq": record.seq,
        "digest": super::model::json_hash(record),
        "min_wallet_version": crate::wallet::protection::WALLET_VERSION_SEALED,
    }))
    .unwrap()
}

fn head_v1_bytes(bytes: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut out = vec![1u8, 1u8];
    out.extend_from_slice(&Sha256::digest(bytes));
    out
}

#[test]
fn forged_or_corrupted_anchor_quarantines_even_without_autonomy() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("anchor-forged");
    wallet::fixture_wallet();
    let owner = owner();
    let acct = anchor::account(&owner);
    let record = read_record();

    // 다른 개인키로 서명한 v2 기준.
    let rogue = alloy::signers::local::PrivateKeySigner::random();
    crate::secure_store::plant_legacy(&acct, &anchor::signed_by(&record, [7u8; 32], &rogue));
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && !check.can_restore && check.can_accept);
    assert!(verify().is_err());

    // 유효 서명의 순번만 바꾼 변조 v2 기준.
    let mut valid: serde_json::Value =
        serde_json::from_slice(&crate::secure_store::get_legacy_raw(&acct).unwrap()).unwrap();
    valid["seq"] = (record.seq + 10).into();
    crate::secure_store::plant_legacy(&acct, &serde_json::to_vec(&valid).unwrap());
    restart();
    assert_eq!(seal_check().state, SealState::Unanchored);

    // 깨진 JSON과 seq=0 v1 기준도 동일하게 격리한다.
    crate::secure_store::plant_legacy(&acct, b"{broken");
    restart();
    assert_eq!(seal_check().state, SealState::Unanchored);
    let mut bad_v1: serde_json::Value = serde_json::from_slice(&legacy_v1_bytes(&record)).unwrap();
    bad_v1["seq"] = 0.into();
    crate::secure_store::plant_legacy(&acct, &serde_json::to_vec(&bad_v1).unwrap());
    restart();
    assert_eq!(seal_check().state, SealState::Unanchored);

    // 재승인으로만 정상 v2 기준으로 복구된다.
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();
}

#[test]
fn downgrading_signed_anchor_to_v1_cannot_bypass_rollback_for_autopay() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-v1-downgrade");
    wallet::fixture_wallet();
    // seq=2: 자율 한도 1 USDC(넓은 정책) 백업.
    enable_autopay();
    let wide = backup(&dir.0);
    let wide_record = read_record();
    // seq=3: 자율 한도를 0으로 잠근 최신 정책.
    let mut s = crate::settings::read_settings();
    s.auto_approve_usdc = "0".into();
    s.limits_by_chain
        .insert(s.chain_id.to_string(), s.top_limits());
    snapshot::write_settings(&s).unwrap();
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );

    // 공격자가 옛 넓은 봉인을 되돌리고 로그인 키체인에 서명 없는 v1 기준을 심는다.
    put_back(&dir.0, &wide);
    crate::secure_store::plant_legacy(&anchor::account(&owner()), &legacy_v1_bytes(&wide_record));
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && !check.can_restore && check.can_accept);
    assert!(verify().is_err());
}

#[test]
fn legacy_v1_anchor_upgrades_seamlessly_and_migrates_matching_v1_ledgers() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-v1-migrate");
    wallet::fixture_wallet();
    let owner = owner();
    let chain_id = crate::settings::read_settings().chain_id;
    let spend_path = dir.0.join(crate::policy::chain_file_name(chain_id, "spend"));
    let pins_path = dir.0.join(crate::policy::chain_file_name(chain_id, "pins"));
    let today = crate::store::current_day();
    let spend_json = serde_json::json!({
        "v": 2,
        "by_owner": { owner.as_str(): { "day": today, "usdc": "5000000", "eth": "0" } }
    })
    .to_string();
    fs::write(&spend_path, &spend_json).unwrap();
    fs::write(&pins_path, b"tampered-pins").unwrap();

    // v0.9.0 상태 재현: 서명 없는 v1 앵커, K_cp 없음, 정상 spend v1 기준점, 불일치 pins v1 기준점.
    let record = read_record();
    let acct = anchor::account(&owner);
    let spend_acct = format!(
        "file-head:v2:{}",
        crate::policy::chain_file_name(chain_id, "spend")
    );
    let pins_acct = format!(
        "file-head:v2:{}",
        crate::policy::chain_file_name(chain_id, "pins")
    );
    crate::secure_store::plant_legacy(&acct, &legacy_v1_bytes(&record));
    crate::secure_store::delete_legacy(&crate::checkpoint_key::account_for_test(&owner));
    crate::secure_store::plant_legacy(&spend_acct, &head_v1_bytes(spend_json.as_bytes()));
    crate::secure_store::plant_legacy(&pins_acct, &head_v1_bytes(b"original-pins"));
    crate::integrity::clear_cache();
    crate::checkpoint_key::clear_cache();
    restart();

    // 자율 권한이 없으면 무중단 통과 + 첫 비밀번호 검증에서 v2 앵커와 정상 spend v2 기준점으로 승격.
    assert_eq!(seal_check().state, SealState::Unverified);
    assert_eq!(
        crate::integrity::check(&spend_path, Some(spend_json.as_bytes())).unwrap(),
        crate::integrity::Check::Verified
    );
    verify().unwrap();

    let promoted_anchor: serde_json::Value =
        serde_json::from_slice(&crate::secure_store::get_legacy_raw(&acct).unwrap()).unwrap();
    assert_eq!(promoted_anchor["v"], 2);
    assert_eq!(crate::secure_store::get_legacy_raw(&spend_acct).unwrap()[0], 2);
    // 불일치하던 pins v1 기준점은 승격하지 않고 손상 감지를 유지한다.
    assert_eq!(crate::secure_store::get_legacy_raw(&pins_acct).unwrap()[0], 1);
    crate::integrity::clear_cache();
    assert_eq!(
        crate::integrity::check(&spend_path, Some(spend_json.as_bytes())).unwrap(),
        crate::integrity::Check::Verified
    );
    assert_eq!(
        crate::integrity::check(&pins_path, Some(b"tampered-pins")).unwrap(),
        crate::integrity::Check::Broken
    );

    // 자율 권한이 켜진 v0.9.0 지갑은 v1 앵커로 롤백은 계속 막고, 현재 봉인은 1회 재승인으로 승격한다.
    enable_autopay();
    let seq2 = read_record();
    crate::secure_store::plant_legacy(&acct, &legacy_v1_bytes(&seq2));
    crate::checkpoint_key::clear_cache();
    restart();
    assert_eq!(seal_check().state, SealState::Unanchored);
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    let v2: serde_json::Value =
        serde_json::from_slice(&crate::secure_store::get_legacy_raw(&acct).unwrap()).unwrap();
    assert_eq!(v2["v"], 2);
}

#[test]
fn protected_keychain_defeats_login_keychain_forgery_and_promotes_signed_anchor() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-protected");
    wallet::fixture_wallet();
    let owner = owner();
    let acct = anchor::account(&owner);
    let before = backup(&dir.0);
    enable_autopay();
    let before_record = SealV1::decode(
        before
            .iter()
            .find(|(n, _)| *n == "seal.json")
            .unwrap()
            .1
            .as_ref()
            .unwrap(),
    )
    .unwrap();

    // 로그인 키체인에 있던 유효 v2 앵커가 보호 키체인 모드에서 자동 승격된다.
    assert!(crate::secure_store::get_legacy_raw(&acct).is_some());
    crate::secure_store::set_protected_mode(true);
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    assert!(crate::secure_store::get_protected_raw(&acct).is_some());
    assert!(crate::secure_store::get_legacy_raw(&acct).is_none());

    // 공격자가 옛 봉인을 되돌리고 로그인 키체인에 옛 v1 기준을 심어도 보호 키체인의 v2가 우선한다.
    put_back(&dir.0, &before);
    crate::secure_store::plant_legacy(&acct, &legacy_v1_bytes(&before_record));
    restart();
    assert_eq!(seal_check().state, SealState::Rollback);
    crate::secure_store::delete_legacy(&acct);
    restart();
    assert_eq!(seal_check().state, SealState::Rollback);
    crate::secure_store::set_protected_mode(false);
}

#[test]
fn missing_or_replaced_checkpoint_key_triggers_unanchored_and_recovers_via_accept() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-missing-kcp");
    wallet::fixture_wallet();
    let owner = owner();
    let key_acct = crate::checkpoint_key::account_for_test(&owner);
    let spend_path = dir.0.join(crate::policy::chain_file_name(
        crate::settings::read_settings().chain_id,
        "spend",
    ));

    // K_cp가 삭제되면 비자율 지갑에서도 Unanchored로 격리되어 재승인 경로가 열린다.
    crate::secure_store::delete_legacy(&key_acct);
    crate::checkpoint_key::clear_cache();
    restart();
    let check = seal_check();
    assert_eq!(check.state, SealState::Unanchored);
    assert!(check.blocked && check.can_accept && !check.can_restore);
    assert!(verify().is_err());

    // 재승인으로 새 K_cp와 서명된 v2 기준이 발급되면 장부 검사·쓰기가 정상 복구된다.
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert_eq!(
        crate::integrity::check(&spend_path, None).unwrap(),
        crate::integrity::Check::Fresh
    );
    restart();
    assert_eq!(seal_check().state, SealState::Unverified);
    verify().unwrap();

    // K_cp를 다른 값으로 덮어써도 동일하게 Unanchored로 격리된다.
    crate::secure_store::plant_legacy(&key_acct, &[5u8; 32]);
    crate::checkpoint_key::clear_cache();
    restart();
    assert_eq!(seal_check().state, SealState::Unanchored);
}

#[test]
fn transient_keychain_backoff_does_not_rotate_existing_checkpoint_key_on_record() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-backoff-no-rotate");
    wallet::fixture_wallet();
    let owner = owner();
    let key_acct = crate::checkpoint_key::account_for_test(&owner);
    let original_key = crate::secure_store::get_legacy_raw(&key_acct).unwrap();
    let spend_path = dir.0.join(crate::policy::chain_file_name(
        crate::settings::read_settings().chain_id,
        "spend",
    ));
    crate::integrity::commit(
        &spend_path,
        b"spend-v2",
        || {
            fs::write(&spend_path, b"spend-v2")
                .map_err(|e| crate::integrity::WriteErr::NotWritten(e.to_string()))
        },
        |e| e,
    )
    .unwrap();

    // anchor 캐시가 SignedV2인 상태에서 checkpoint_key 캐시만 비우고 저장소 오류를 주입해
    // checkpoint_key::CACHE에 30초 Failed 백오프가 실제로 남도록 만든다.
    let _ = seal_check();
    crate::checkpoint_key::clear_cache();
    crate::secure_store::set_failing_keep_cache(true);
    let _ = crate::integrity::check(&spend_path, Some(b"spend-v2"));
    crate::secure_store::set_failing_keep_cache(false);
    // 비자율 지갑은 checkpoint_key 실패 백오프 상태에서도 설정 변경(SealChange)에 진입할 수 있다.
    let permit = finance::wallet_mutation().unwrap();
    let mut change = super::change::SealChange::begin(&permit).unwrap();
    let mut s = change.source().clone();
    s.notify_auto = !s.notify_auto;
    change.settings(&s).unwrap();
    let keys = change
        .signing_keys(Some(zeroize::Zeroizing::new("pw".into())))
        .unwrap();
    change
        .commit(&permit, keys.as_ref(), || snapshot::write_settings(&s))
        .unwrap();
    drop(permit);
    assert_eq!(
        crate::secure_store::get_legacy_raw(&key_acct).unwrap(),
        original_key
    );
    crate::integrity::clear_cache();
    assert_eq!(
        crate::integrity::check(&spend_path, Some(b"spend-v2")).unwrap(),
        crate::integrity::Check::Verified
    );
}

#[test]
fn delayed_legacy_upgrade_initialization_also_migrates_v1_ledgers() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-v3-delayed");
    let old = wallet::fixture_legacy_wallet();
    let chain_id = crate::settings::read_settings().chain_id;
    let spend_path = dir.0.join(crate::policy::chain_file_name(chain_id, "spend"));
    let spend_acct = format!(
        "file-head:v2:{}",
        crate::policy::chain_file_name(chain_id, "spend")
    );
    // 자율 한도가 켜진 v3 지갑: upgrade_legacy가 v4로 먼저 교체하고 Uninitialized로 검토를 요구한다.
    let mut s = crate::settings::read_settings();
    s.wallet_owner = Some(owner().to_string());
    s.auto_approve_usdc = "1".into();
    s.limits_by_chain
        .insert(s.chain_id.to_string(), s.top_limits());
    snapshot::write_settings(&s).unwrap();
    fs::write(&spend_path, b"delayed-spend").unwrap();
    crate::secure_store::plant_legacy(&spend_acct, &head_v1_bytes(b"delayed-spend"));
    crate::integrity::clear_cache();
    crate::checkpoint_key::clear_cache();
    restart();

    let dec = wallet::decrypt_protected(&old, "pw").unwrap();
    let prepared = old.prepare_v4("pw", &dec).unwrap();
    assert_eq!(
        super::upgrade_legacy(&old, prepared, &dec.phrase)
            .err()
            .as_deref(),
        Some(gate::BLOCKED)
    );
    assert_eq!(seal_check().state, SealState::Uninitialized);
    assert_eq!(
        seal_initialize("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert_eq!(crate::secure_store::get_legacy_raw(&spend_acct).unwrap()[0], 2);
    crate::integrity::clear_cache();
    assert_eq!(
        crate::integrity::check(&spend_path, Some(b"delayed-spend")).unwrap(),
        crate::integrity::Check::Verified
    );
}

#[test]
fn legacy_v3_wallet_upgrade_migrates_existing_v1_ledgers_to_v2() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("anchor-v3-upgrade");
    wallet::fixture_legacy_wallet();
    let chain_id = crate::settings::read_settings().chain_id;
    let spend_path = dir.0.join(crate::policy::chain_file_name(chain_id, "spend"));
    let spend_acct = format!(
        "file-head:v2:{}",
        crate::policy::chain_file_name(chain_id, "spend")
    );
    // v3 레거시 지갑 + 기존 v1 장부 기준점 상태 구성.
    fs::write(&spend_path, b"legacy-spend").unwrap();
    crate::secure_store::plant_legacy(&spend_acct, &head_v1_bytes(b"legacy-spend"));
    crate::integrity::clear_cache();
    crate::checkpoint_key::clear_cache();
    restart();

    assert_eq!(seal_check().state, SealState::Uninitialized);
    assert_eq!(
        seal_initialize("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert_eq!(crate::secure_store::get_legacy_raw(&spend_acct).unwrap()[0], 2);
    crate::integrity::clear_cache();
    assert_eq!(
        crate::integrity::check(&spend_path, Some(b"legacy-spend")).unwrap(),
        crate::integrity::Check::Verified
    );
}
