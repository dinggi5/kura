use super::{commands::*, diff::SealState, model::*, *};
use crate::{
    finance,
    policy::WalletOwner,
    settings::Settings,
    store::{fault, test_dir},
    wallet,
};
use alloy::primitives::{eip191_hash_message, keccak256};
use std::fs;

const PHRASE: &str = "test test test test test test test test test test test junk";
const OWNER: &str = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const OTHER: &str = "0x1111111111111111111111111111111111111111";

fn defaults() -> Settings {
    Settings {
        wallet_owner: Some(OWNER.into()),
        ..Default::default()
    }
    .hydrated()
}

#[test]
fn eip191_golden() {
    let owner = WalletOwner::parse(OWNER).unwrap();
    let snapshot = SealSnapshot {
        settings: SealedSettings::parse(&defaults(), &owner).unwrap(),
        trusted: Chains::default(),
        agents: None,
        trusted_sellers: None,
    };
    let root = root_signer();
    let id = std::array::from_fn(|i| i as u8);
    let mut r = SealV1::sign(snapshot, id, 1, &root).unwrap();
    assert_eq!(
        r.settings_hash.to_string(),
        "0x8bd03ba7875f4685b3a5cc1a073dd10510ec151149ed0b58e9eab113b721fde9"
    );
    assert_eq!(
        r.trusted_hash.to_string(),
        "0x760a413006c7770c016719a2ec4ca90887ea2f22df4f25256fe568b8fead55a1"
    );
    assert_eq!(r.agents_hash, keccak256(b""));
    assert_eq!(
        r.agents_hash.to_string(),
        "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
    );
    assert_eq!(
        eip191_hash_message(r.message()).to_string(),
        "0xefd5d59291e60f1d0b52efe90859e683f2cd60e4176f4f3d643c6bd74fb13681"
    );
    assert_eq!(r.sig.to_string(),"0x3867a6ec2bb49fa25ca3d24976fa854c6e998e6d3256baf9065aefccea429f0425fd046aa25a3ba8707e6710817f154706c5f5621fd6df2e17b6d10a0b1ae67c1c");
    r.verify(&owner, id).unwrap();
    r.sig[64] = 1;
    assert!(r.verify(&owner, id).is_err());
}

fn root_signer() -> alloy::signers::local::PrivateKeySigner {
    let w: wallet::EncryptedWallet = serde_json::from_value(serde_json::json!({
        "version":3,"address":OWNER,"salt":"","nonce":"","ciphertext":""
    }))
    .unwrap();
    wallet::identity::verify_encrypted_and_derive(PHRASE, &w, 0)
        .unwrap()
        .1
}

#[test]
fn v09_fields_keep_v08_hashes_until_used_and_reject_noncanonical_forms() {
    use crate::policy::TrustedSeller;
    let owner = WalletOwner::parse(OWNER).unwrap();
    let base = SealSnapshot {
        settings: SealedSettings::parse(&defaults(), &owner).unwrap(),
        trusted: Chains::default(),
        agents: None,
        trusted_sellers: None,
    };
    // 새 필드가 비어 있으면 직렬화와 해시가 v0.8과 같다.
    let json = serde_json::to_value(&base).unwrap();
    assert!(json.get("trusted_sellers").is_none());
    assert!(json["settings"]["limits_by_chain"]["8453"]
        .get("auto_daily_usdc")
        .is_none());
    let v08: SealSnapshot = serde_json::from_value(json).unwrap();
    assert_eq!(v08, base);
    let (s0, t0, a0) = base.hashes();

    let mut s = defaults();
    s.auto_daily_usdc = "5".into();
    s.limits_by_chain.get_mut("8453").unwrap().auto_daily_usdc = "5".into();
    let mut ext = base.clone();
    ext.settings = SealedSettings::parse(&s, &owner).unwrap();
    let units = &ext.settings.limits_by_chain;
    assert_eq!(units.main.auto_daily_usdc.as_deref(), Some("5000000"));
    assert_eq!(units.test.auto_daily_usdc, None);
    assert_eq!(units.main.display().unwrap().auto_daily_usdc, "5");
    ext.validate().unwrap();
    let (s1, t1, a1) = ext.hashes();
    assert_ne!(s0, s1);
    assert_eq!((t0, a0), (t1, a1));

    let pair = |o: &str| TrustedSeller::normalize(o, OTHER).unwrap();
    ext.trusted_sellers = Some(Chains {
        main: vec![pair("https://a.example"), pair("https://b.example")],
        test: vec![],
    });
    ext.validate().unwrap();
    let (s2, t2, _) = ext.hashes();
    assert_eq!(s1, s2);
    assert_ne!(t1, t2);
    let mut swapped = ext.clone();
    let list = swapped.trusted_sellers.as_mut().unwrap();
    std::mem::swap(&mut list.main, &mut list.test);
    assert_ne!(swapped.hashes().1, t2);

    let invalid = |f: &dyn Fn(&mut SealSnapshot)| {
        let mut bad = ext.clone();
        f(&mut bad);
        bad.validate().is_err()
    };
    assert!(invalid(&|b| b.settings.limits_by_chain.test.auto_daily_usdc = Some("0".into())));
    assert!(invalid(&|b| b.settings.limits_by_chain.main.auto_daily_usdc = Some("05".into())));
    assert!(invalid(&|b| b.trusted_sellers = Some(Chains::default())));
    assert!(invalid(&|b| b.trusted_sellers.as_mut().unwrap().main.reverse()));
    assert!(invalid(&|b| {
        let main = &mut b.trusted_sellers.as_mut().unwrap().main;
        main.push(main[1].clone());
    }));
    assert!(invalid(&|b| {
        b.trusted_sellers.as_mut().unwrap().test = vec![TrustedSeller {
            origin: "https://xn--80ak6aa92e.com".into(),
            pay_to: OTHER.into(),
        }];
    }));
    assert!(invalid(&|b| {
        b.trusted_sellers.as_mut().unwrap().test = vec![TrustedSeller {
            origin: "https://A.example".into(),
            pay_to: OTHER.into(),
        }];
    }));
    assert!(invalid(&|b| {
        b.trusted_sellers.as_mut().unwrap().test = (0..=crate::policy::MAX_TRUSTED_SELLERS)
            .map(|i| pair(&format!("https://s{i:04}.example")))
            .collect();
    }));

    // 서명·디코딩 왕복, 배열 모양 위장은 거부한다.
    let id = [3u8; 16];
    let record = SealV1::sign(ext, id, 2, &root_signer()).unwrap();
    let bytes = record.encode().unwrap();
    SealV1::decode(&bytes).unwrap().verify(&owner, id).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for shape in [
        serde_json::json!(null),
        serde_json::json!([[], []]),
        serde_json::json!({"8453": [["https://a.example", OTHER]], "84532": []}),
    ] {
        let mut bad = raw.clone();
        bad["snapshot"]["trusted_sellers"] = shape;
        assert!(SealV1::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
}

#[test]
fn v08_files_without_new_fields_still_verify_after_upgrade() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-v08-upgrade");
    wallet::fixture_wallet();
    let chain = crate::settings::read_settings().chain_id;
    let trusted = dir.0.join(crate::policy::chain_file_name(chain, "trusted"));
    for file in ["seal.json".into(), trusted.clone()] {
        let text = fs::read_to_string(dir.0.join(file)).unwrap();
        assert!(!text.contains("auto_daily_usdc") && !text.contains("sellers"));
    }
    // 이전 판 앱이 쓴 설정 파일에는 자율 하루 한도 키가 없다.
    let path = dir.0.join("settings.json");
    let mut s: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    s.as_object_mut().unwrap().remove("auto_daily_usdc");
    for l in s["limits_by_chain"].as_object_mut().unwrap().values_mut() {
        l.as_object_mut().unwrap().remove("auto_daily_usdc");
    }
    fs::write(&path, serde_json::to_vec_pretty(&s).unwrap()).unwrap();
    crate::seal::restart_for_test();
    let check = seal_check();
    assert!(matches!(check.state, SealState::Ok | SealState::Unverified));
    assert!(check.items.is_empty());
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let policy = gate::VerifiedPolicy::verify(&keys).unwrap();
    assert_eq!(policy.limits.auto_daily_usdc, "0");
    assert!(policy.trusted_sellers.is_empty());
    assert_eq!(seal_check().state, SealState::Ok);
    assert!(!gate::verification_required());
}

#[test]
fn trust_additions_and_autopay_daily_raises_relax_the_policy() {
    use crate::policy::TrustedSeller;
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-trust-relax");
    wallet::fixture_wallet();
    let permit = finance::wallet_mutation().unwrap();
    let owner = WalletOwner::parse(OWNER).unwrap();
    let chain = crate::settings::read_settings().chain_id;
    let pair = TrustedSeller::normalize("https://api.example", OTHER).unwrap();
    let mut c = change::SealChange::begin(&permit).unwrap();
    assert!(!c.relaxes_policy());
    c.trusted(chain, &owner, &[OTHER.into()]).unwrap();
    assert!(c.relaxes_policy());
    let mut c = change::SealChange::begin(&permit).unwrap();
    c.trusted_sellers(chain, &owner, std::slice::from_ref(&pair))
        .unwrap();
    assert!(c.relaxes_policy());
    // 다시 비우면 기존 봉인 형식으로 돌아가고 넓힘도 아니다.
    c.trusted_sellers(chain, &owner, &[]).unwrap();
    assert!(!c.relaxes_policy());
    let other = if chain == CHAINS[0] { CHAINS[1] } else { CHAINS[0] };
    assert_eq!(
        c.trusted_sellers(other, &owner, &[pair]).unwrap_err(),
        STALE
    );
    let mut c = change::SealChange::begin(&permit).unwrap();
    let mut s = c.source().clone();
    s.auto_daily_usdc = "5".into();
    s.limits_by_chain
        .get_mut(&chain.to_string())
        .unwrap()
        .auto_daily_usdc = "5".into();
    c.settings(&s).unwrap();
    assert!(c.relaxes_policy());
}

fn read_record() -> SealV1 {
    serde_json::from_slice(&fs::read(crate::store::data_dir().unwrap().join("seal.json")).unwrap())
        .unwrap()
}

fn digest() -> String {
    seal_check().digest.unwrap()
}

#[test]
fn strict_inputs_and_canonical_units() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-strict");
    wallet::fixture_wallet();
    let owner = WalletOwner::parse(OWNER).unwrap();
    let path = dir.0.join("settings.json");
    let parse = |raw: &str| {
        fs::write(&path, raw).unwrap();
        snapshot::Disk::read()
            .unwrap()
            .current(&owner, false)
            .map(|c| c.snapshot)
    };
    let mut s = defaults();
    let json = serde_json::to_string(&s).unwrap();
    let base = parse(&json).unwrap();
    let mut value = serde_json::to_value(&s).unwrap();
    value["single_usdc"] = "5.000000".into();
    value["limits_by_chain"]["8453"]["single_usdc"] = "5.0".into();
    assert_eq!(
        base,
        parse(&serde_json::to_string_pretty(&value).unwrap()).unwrap()
    );
    for invalid in ["0", "-1", "", "0.0000001", "NaN"] {
        s.single_usdc = invalid.into();
        s.limits_by_chain.get_mut("8453").unwrap().single_usdc = invalid.into();
        assert!(parse(&serde_json::to_string(&s).unwrap()).is_err());
    }
    for key in ["08453", "1", "84532"] {
        assert!(parse(&json.replace("\"8453\":", &format!("\"{key}\":"))).is_err());
    }
    assert!(parse(&json.replacen(
        "\"8453\":",
        &format!("\"8453\":{},\"8453\":", value["limits_by_chain"]["8453"]),
        1
    ))
    .is_err());
    assert!(parse(&json.replacen("\"5\"", "\"7\"", 1)).is_err());
    let mut s = defaults();
    s.limits_by_chain.get_mut("84532").unwrap().single_eth = "0".into();
    assert_ne!(base, parse(&serde_json::to_string(&s).unwrap()).unwrap());
    assert_eq!(seal_check().state, SealState::Changed);
    assert!(seal_check()
        .items
        .iter()
        .any(|i| i.field == "single_eth" && i.chain_id == Some(84532)));
}

#[test]
fn trusted_normalization_owner_isolation_and_registry() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-trusted");
    wallet::fixture_wallet();
    let owner = WalletOwner::parse(OWNER).unwrap();
    let path = dir.0.join("trusted-8453.json");
    let read = |buckets: &str| {
        fs::write(&path, format!(r#"{{"v":2,"by_owner":{{{buckets}}}}}"#)).unwrap();
        snapshot::Disk::read()
            .unwrap()
            .current(&owner, false)
            .map(|c| c.snapshot)
    };
    assert_eq!(
        read(&format!(r#""{OTHER}":["{OTHER}"]"#)).unwrap(),
        read_record().snapshot
    );
    let a = read(&format!(
        r#""{OWNER}":[" {OTHER} ","{}","{OTHER}"]"#,
        OWNER.to_uppercase()
    ))
    .unwrap();
    let b = read(&format!(r#""{OWNER}":["{OWNER}","{OTHER}"]"#)).unwrap();
    assert_eq!(a, b);
    let mut swapped = a.clone();
    std::mem::swap(&mut swapped.trusted.main, &mut swapped.trusted.test);
    assert_ne!(a.hashes(), swapped.hashes());
    for bad in ["0x1", "0x0000000000000000000000000000000000000000", ""] {
        assert!(read(&format!(r#""{OWNER}":["{bad}"]"#)).is_err());
    }
    assert!(read(&format!(r#""{OWNER}":[]," {} ":[]"#, OWNER.to_uppercase())).is_err());
    read("").unwrap();
    // 손상된 등록부는 받아들일 수 없고, 초기화는 등록부를 비운 새 기준을 서명한다.
    fs::write(dir.0.join("agents.json"), "[]").unwrap();
    assert_eq!(seal_check().state, SealState::Invalid);
    assert!(!seal_check().can_accept);
    assert!(seal_check().can_reset);
    assert_eq!(
        seal_reset("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert!(!dir.0.join("agents.json").exists());
    assert!(read_record().snapshot.agents.is_none());
}

#[test]
fn protected_changes_require_signer_and_pin_policy() {
    use change::SealChange;
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-commit");
    wallet::fixture_wallet();
    wallet::add_account("pw".into()).unwrap();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    assert_ne!(keys.payment.address(), keys.seal.address());
    let policy = gate::VerifiedPolicy::verify(&keys).unwrap();
    assert_eq!(policy.account, 1);
    policy.revalidate().unwrap();
    let permit = finance::wallet_mutation().unwrap();
    let mut s = crate::settings::read_settings();
    s.lang = Some("en".into());
    let old = read_record();
    let mut edit = SealChange::begin(&permit).unwrap();
    edit.settings(&s).unwrap();
    edit.commit(&permit, None, || snapshot::write_settings(&s))
        .unwrap();
    assert_eq!(old.seq, read_record().seq);
    s.rpc_url = "https://example.com/?secret=token".into();
    let mut edit = SealChange::begin(&permit).unwrap();
    edit.settings(&s).unwrap();
    assert_eq!(
        edit.commit::<()>(&permit, None, || panic!()).unwrap_err(),
        NEEDS_UNLOCK
    );
    let mut edit = SealChange::begin(&permit).unwrap();
    edit.trusted(policy.chain_id, &keys.owner, &[OTHER.into()])
        .unwrap();
    assert_eq!(
        edit.commit::<()>(&permit, None, || panic!()).unwrap_err(),
        NEEDS_UNLOCK
    );
    let mut edit = SealChange::begin(&permit).unwrap();
    edit.settings(&s).unwrap();
    edit.commit(&permit, Some(&keys), || snapshot::write_settings(&s))
        .unwrap();
    let new = read_record();
    assert_eq!(new.seq, old.seq + 1);
    assert!(!fs::read_to_string(dir.0.join("seal.json"))
        .unwrap()
        .contains("secret"));
    let next = gate::VerifiedPolicy::verify(&keys).unwrap();
    assert_eq!(next.rpc_url, s.rpc_url);
    assert_eq!(policy.revalidate().unwrap_err(), STALE);
    next.revalidate().unwrap();
    fs::write(dir.0.join("seal.json"), serde_json::to_vec(&old).unwrap()).unwrap();
    assert_eq!(seal_check().state, SealState::Rollback);
    assert!(!seal_check().can_restore);
    assert!(SealChange::begin(&permit).is_err());
}

#[test]
fn recovery_rechecks_review_and_replaces_lost_baseline() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-recovery");
    let w = wallet::fixture_wallet();
    let reviewed = digest();
    let mut s = crate::settings::read_settings();
    s.auto_trusted_only = false;
    s.auto_approve_usdc = "1".into();
    s.auto_daily_usdc = "1".into();
    s.limits_by_chain
        .insert(s.chain_id.to_string(), s.top_limits());
    snapshot::write_settings(&s).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Changed);
    assert!(check.can_restore && check.can_accept && check.blocked);
    assert_eq!(
        seal_accept("pw".into(), reviewed).err().as_deref(),
        Some(STALE)
    );
    assert!(seal_accept("wrong".into(), digest()).is_err());
    assert_eq!(
        seal_restore("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert!(crate::settings::read_settings().auto_trusted_only);
    let seal = dir.0.join("seal.json");
    let bytes = fs::read(&seal).unwrap();
    fs::remove_file(&seal).unwrap();
    assert_eq!(seal_check().state, SealState::Missing);
    assert!(!seal_check().can_restore);
    let old_epoch = finance::FINANCE_GATE.session_epoch();
    assert_eq!(
        seal_accept("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert_ne!(wallet::read_encrypted().unwrap().wallet_id, w.wallet_id);
    assert!(finance::FINANCE_GATE.session_epoch() > old_epoch);
    fs::write(seal, bytes).unwrap();
    assert_eq!(seal_check().state, SealState::Invalid);
    assert!(!seal_check().can_restore);
}

#[test]
fn missing_files_never_auto_heal_and_writes_fail_closed() {
    let _serial = finance::TEST_GATE.blocking_lock();
    for file in [
        "settings.json",
        "trusted.json",
        "trusted-8453.json",
        "seal.json",
    ] {
        let dir = test_dir::use_temp("seal-missing");
        wallet::fixture_wallet();
        let p = dir.0.join(file);
        let bytes = fs::read(&p).unwrap();
        fs::remove_file(&p).unwrap();
        assert_eq!(seal_check().state, SealState::Missing);
        assert!(!p.exists());
        fs::write(&p, bytes).unwrap();
        assert!(seal_check().blocked);
        let permit = finance::wallet_mutation().unwrap();
        assert!(change::SealChange::begin(&permit).is_err());
    }
    for fail in [fault::Fail::NotWritten, fault::Fail::NotDurable] {
        let _dir = test_dir::use_temp("seal-write-fault");
        wallet::fixture_wallet();
        let keys = wallet::storage::unlock_verified("pw").unwrap();
        let permit = finance::wallet_mutation().unwrap();
        let mut s = crate::settings::read_settings();
        s.lock_on_blur = true;
        let mut edit = change::SealChange::begin(&permit).unwrap();
        edit.settings(&s).unwrap();
        let saved = edit.commit(&permit, Some(&keys), || {
            snapshot::write_settings(&s)?;
            fault::next(fail);
            Ok(())
        });
        assert!(saved.is_err());
        assert_eq!(seal_check().state, SealState::WriteFailed);
        assert!(gate::VerifiedPolicy::verify(&keys).is_err());
    }
}

#[test]
fn noncanonical_signature_domain_and_snapshot_substitution_fail() {
    use alloy::{primitives::U256, signers::SignerSync};
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-signatures");
    let w = wallet::fixture_wallet();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let record = read_record();
    let id = record.wallet_id.0;
    let verify = |r: &SealV1| r.verify(&keys.owner, id).is_ok();
    let mut bad = record.clone();
    bad.snapshot.settings.lock_on_blur = true;
    assert!(!verify(&bad));
    bad = record.clone();
    bad.v = 2;
    assert!(!verify(&bad));
    let mut msg = record.message();
    msg[0] ^= 1;
    bad = record.clone();
    bad.sig = keys.seal.sign_message_sync(&msg).unwrap().as_bytes().into();
    assert!(!verify(&bad));
    let other = wallet::identity::verify_encrypted_and_derive(PHRASE, &w, 1)
        .unwrap()
        .1;
    assert!(SealV1::sign(record.snapshot.clone(), id, 1, &other).is_err());
    bad = record.clone();
    let n = U256::from_str_radix(
        "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141",
        16,
    )
    .unwrap();
    let high = n - U256::from_be_slice(&bad.sig[32..64]);
    bad.sig[32..64].copy_from_slice(&high.to_be_bytes::<32>());
    bad.sig[64] = 55 - bad.sig[64];
    assert!(!verify(&bad));
    let mut json = serde_json::to_value(&record).unwrap();
    json["unexpected"] = true.into();
    assert!(serde_json::from_value::<SealV1>(json).is_err());
}

#[test]
fn competing_sequence_and_size_limit() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-sequence");
    wallet::fixture_wallet();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let mut record = read_record();
    record.snapshot.settings.agent_lookup = false;
    let competing =
        SealV1::sign(record.snapshot, record.wallet_id.0, record.seq, &keys.seal).unwrap();
    storage::save(&competing).unwrap();
    assert_eq!(seal_check().state, SealState::Rollback);
    let mut giant = competing;
    giant.snapshot.trusted.main.push("x".repeat(MAX_SEAL_BYTES));
    assert!(storage::save(&giant).is_err());
    fs::write(dir.0.join("seal.json"), vec![b' '; MAX_SEAL_BYTES + 1]).unwrap();
    assert_eq!(seal_check().state, SealState::Invalid);
    assert!(!seal_check().can_restore);
}

#[test]
fn reset_after_corruption_keeps_other_owner_buckets_and_emergency_lock() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-reset");
    let w = wallet::fixture_wallet();
    let path = dir.0.join("trusted.json");
    fs::write(
        &path,
        format!(r#"{{"v":2,"by_owner":{{"{OWNER}":["{OTHER}"],"{OTHER}":["{OWNER}"]}}}}"#),
    )
    .unwrap();
    fs::write(dir.0.join("seal.json"), "{").unwrap();
    fs::write(dir.0.join("settings.json"), "{").unwrap();
    assert!(!seal_check().can_accept);
    finance::FINANCE_GATE.set_emergency_locked(true);
    let result = seal_reset("pw".into(), digest());
    let locked = finance::FINANCE_GATE.is_emergency_locked();
    finance::FINANCE_GATE.set_emergency_locked(false);
    assert!(locked);
    assert_eq!(result.unwrap().state, SealState::Ok);
    let new = wallet::read_encrypted().unwrap();
    assert_ne!(w.wallet_id, new.wallet_id);
    let trusted: crate::trusted::store::TrustedFileV2 =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(trusted.by_owner[OTHER], [OWNER]);
    assert!(trusted.by_owner[OWNER].is_empty());
    assert_eq!(crate::settings::read_settings().auto_approve_usdc, "0");
}

#[test]
fn concurrent_edit_does_not_sign_unreviewed_changes() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-race");
    wallet::fixture_wallet();
    let permit = finance::wallet_mutation().unwrap();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let mut change = change::SealChange::begin(&permit).unwrap();
    let mut s = change.source().clone();
    assert_eq!(change.trusted_source().unwrap().len(), 0);
    s.notify_auto = false;
    change.settings(&s).unwrap();
    s.auto_trusted_only = false;
    assert_eq!(
        change
            .commit(&permit, Some(&keys), || snapshot::write_settings(&s))
            .unwrap_err(),
        STALE
    );
    assert_eq!(read_record().seq, 1);
    assert!(seal_check().blocked);
}

#[test]
fn reimport_keeps_prior_trust_for_review_without_granting_it() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-reimport");
    let first = wallet::fixture_wallet();
    let chain = crate::settings::read_settings().chain_id;
    let owner = WalletOwner::parse(OWNER).unwrap();
    crate::trusted::trust_addr_for_owner(chain, &owner, OTHER).unwrap();
    fs::remove_file(dir.0.join("wallet.enc")).unwrap();
    let next = wallet::fixture_wallet();
    assert_ne!(first.wallet_id, next.wallet_id);
    let review = seal_check();
    assert!(review.blocked && review.can_restore && review.can_accept);
    assert_eq!(review.state, SealState::Changed);
    assert!(read_record()
        .snapshot
        .trusted
        .get(chain)
        .unwrap()
        .is_empty());
    assert!(review
        .items
        .iter()
        .any(|i| i.after.as_deref() == Some(OTHER)));
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    assert!(gate::VerifiedPolicy::verify(&keys).is_err());
    seal_accept("pw".into(), digest()).unwrap();
    assert_eq!(
        gate::VerifiedPolicy::verify(&keys).unwrap().trusted,
        [OTHER]
    );
}

#[test]
fn unreadable_wallet_and_hidden_account_substitution_invalidate_policy() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-bad-header");
    let w = wallet::fixture_wallet();
    let keys = wallet::storage::unlock_verified("pw").unwrap();
    let pinned = gate::VerifiedPolicy::verify(&keys).unwrap();
    let path = dir.0.join("wallet.enc");
    let mut raw = serde_json::to_value(&w).unwrap();
    raw["accounts"] = serde_json::json!([{"address":OTHER,"index":0}]);
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(pinned.revalidate().is_err());
    fs::write(&path, serde_json::to_vec(&w).unwrap()).unwrap();
    seal_restore("pw".into(), digest()).unwrap();
    fs::write(&path, "{").unwrap();
    assert_eq!(seal_check().state, SealState::Unreadable);
    fs::write(&path, serde_json::to_vec(&w).unwrap()).unwrap();
    assert!(seal_check().blocked);
}

#[test]
fn cold_start_requires_authenticated_wallet_and_never_recreates_missing_seal() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let original = test_dir::use_temp("seal-original");
    wallet::fixture_wallet();
    for include_seal in [true, false] {
        let dir = test_dir::use_temp("seal-cold-start");
        for file in [
            "wallet.enc",
            "settings.json",
            "trusted.json",
            "trusted-8453.json",
            "seal.json",
        ] {
            if file != "seal.json" || include_seal {
                fs::copy(original.0.join(file), dir.0.join(file)).unwrap();
            }
        }
        let state = seal_check();
        assert!(state.blocked);
        let keys = wallet::storage::unlock_verified("pw").unwrap();
        if include_seal {
            assert_eq!(state.state, SealState::Unverified);
            gate::VerifiedPolicy::verify(&keys).unwrap();
            assert_eq!(seal_check().state, SealState::Ok);
        } else {
            assert_eq!(state.state, SealState::Missing);
            assert!(gate::VerifiedPolicy::verify(&keys).is_err());
            assert!(!dir.0.join("seal.json").exists());
        }
    }
}

#[test]
fn reset_quarantines_invalid_trust_and_preserves_valid_buckets_and_chain() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-trust-reset");
    wallet::fixture_wallet();
    let mut settings = crate::settings::get_settings();
    settings.chain_id = crate::policy::BASE_SEPOLIA_ID;
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    let data = serde_json::json!({"v":2,"by_owner":{(OTHER): [OWNER], (OWNER):42}});
    fs::write(dir.0.join("trusted.json"), data.to_string()).unwrap();
    fs::write(dir.0.join("trusted-8453.json"), "{").unwrap();
    let check = seal_check();
    assert!(check.can_reset && !check.can_accept && !check.can_restore);
    assert_eq!(
        seal_reset("pw".into(), check.digest.unwrap())
            .unwrap()
            .state,
        SealState::Ok
    );
    assert_eq!(
        crate::settings::read_settings().chain_id,
        crate::policy::BASE_SEPOLIA_ID
    );
    let trusted: crate::trusted::store::TrustedFileV2 =
        serde_json::from_slice(&fs::read(dir.0.join("trusted.json")).unwrap()).unwrap();
    assert!(trusted.by_owner[OWNER].is_empty());
    assert_eq!(trusted.by_owner[OTHER], [OWNER]);
    let backups = fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".broken."))
        .count();
    assert_eq!(backups, 2);
}

#[test]
fn open_session_cannot_sign_relaxations_on_either_chain() {
    use crate::settings::{get_settings, set_settings};
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-relaxation");
    wallet::fixture_wallet();
    let mut base = get_settings();
    base.lock_on_blur = true;
    base.auto_trusted_only = true;
    base.auto_lock_mins = "9".into();
    set_settings(base, Some("pw".into())).unwrap();
    crate::session::unlock_for_test().unwrap();
    let base = get_settings();
    let epoch = finance::FINANCE_GATE.session_epoch();
    let check = |s| {
        assert_eq!(set_settings(s, None).unwrap_err(), NEEDS_UNLOCK);
        assert!(crate::session::is_live(epoch));
    };
    for (fields, raised) in [
        (&["daily_eth"][..], "100"),
        (&["single_eth"][..], "100"),
        (&["daily_usdc"][..], "100"),
        (&["single_usdc"][..], "100"),
        (&["auto_approve_usdc", "auto_daily_usdc"][..], "5"),
        (&["auto_daily_usdc"][..], "5"),
    ] {
        for id in CHAINS {
            let mut data = serde_json::to_value(&base).unwrap();
            for &field in fields {
                if id == base.chain_id {
                    data[field] = raised.into();
                }
                data["limits_by_chain"][id.to_string()][field] = raised.into();
            }
            check(serde_json::from_value(data).unwrap());
        }
    }
    check(Settings {
        auto_trusted_only: false,
        ..base.clone()
    });
    check(Settings {
        lock_on_blur: false,
        ..base.clone()
    });
    check(Settings {
        agent_lookup: false,
        ..base.clone()
    });
    check(Settings {
        chain_id: *CHAINS.iter().find(|&&id| id != base.chain_id).unwrap(),
        ..base.clone()
    });
    for mins in ["0", "10"] {
        check(Settings {
            auto_lock_mins: mins.into(),
            ..base.clone()
        });
    }
    let new = Settings {
        rpc_url: "https://rpc.example".into(),
        ..base
    };
    check(new.clone());
    assert!(set_settings(new.clone(), Some("wrong".into())).is_err());
    assert!(crate::session::is_live(epoch));
    set_settings(new, Some("pw".into())).unwrap();
    assert!(!crate::session::is_live(epoch));
    assert_eq!(seal_check().state, SealState::Ok);
}

#[test]
fn reset_preserves_the_oversized_trust_file_before_replacing_it() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-oversized");
    wallet::fixture_wallet();
    let path = dir.0.join("trusted.json");
    let size = 4 * 1024 * 1024 + 1;
    fs::File::create(&path).unwrap().set_len(size).unwrap();
    let review = seal_check();
    assert!(review.can_reset);
    assert_eq!(
        seal_reset("pw".into(), review.digest.unwrap())
            .unwrap()
            .state,
        SealState::Ok
    );
    let backup = fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("trusted.json.broken.")
        })
        .unwrap();
    assert_eq!(backup.metadata().unwrap().len(), size);
    assert!(path.metadata().unwrap().len() < size);
}

#[test]
fn disabling_agent_lookup_requires_password_and_clears_session() {
    use crate::settings::{get_settings, set_settings};
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-agent-lookup");
    wallet::fixture_wallet();
    let mut base = get_settings();
    base.agent_lookup = true;
    set_settings(base, Some("pw".into())).unwrap();
    crate::session::unlock_for_test().unwrap();
    let epoch = finance::FINANCE_GATE.session_epoch();
    let mut disabled = get_settings();
    disabled.agent_lookup = false;
    assert_eq!(
        set_settings(disabled.clone(), None).unwrap_err(),
        NEEDS_UNLOCK
    );
    assert!(crate::session::is_live(epoch));
    set_settings(disabled, Some("pw".into())).unwrap();
    assert!(!crate::session::is_live(epoch));
    assert!(!get_settings().agent_lookup);
    // 다시 켜는 변경(강화)은 열린 세션만으로 서명할 수 있다.
    crate::session::unlock_for_test().unwrap();
    let mut enabled = get_settings();
    enabled.agent_lookup = true;
    set_settings(enabled, None).unwrap();
    assert!(get_settings().agent_lookup);
}

#[test]
fn reset_chain_id_prefers_verified_seal_then_valid_settings_then_default() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("seal-reset-chain");
    wallet::fixture_wallet();
    // 검증된 봉인은 Base Sepolia인데 손상된 settings.json이 메인넷을 가리켜도 봉인 체인을 우선한다.
    fs::write(
        dir.0.join("settings.json"),
        serde_json::json!({"chain_id": crate::policy::BASE_MAINNET_ID, "single_usdc": "-1"})
            .to_string(),
    )
    .unwrap();
    let check = seal_check();
    assert_eq!(check.reset_chain_id, crate::policy::BASE_SEPOLIA_ID);
    assert_eq!(
        seal_reset("pw".into(), check.digest.unwrap())
            .unwrap()
            .state,
        SealState::Ok
    );
    assert_eq!(
        crate::settings::read_settings().chain_id,
        crate::policy::BASE_SEPOLIA_ID
    );

    // 검증된 봉인이 메인넷으로 변경된 뒤 settings.json을 Sepolia로 변조해도 reset_chain_id는 메인넷이다.
    let mut main = crate::settings::get_settings();
    main.chain_id = crate::policy::BASE_MAINNET_ID;
    crate::settings::set_settings(main.clone(), Some("pw".into())).unwrap();
    fs::write(
        dir.0.join("settings.json"),
        serde_json::json!({"chain_id": crate::policy::BASE_SEPOLIA_ID, "broken": true}).to_string(),
    )
    .unwrap();
    let check = seal_check();
    assert_eq!(check.reset_chain_id, crate::policy::BASE_MAINNET_ID);
    seal_reset("pw".into(), check.digest.unwrap()).unwrap();
    assert_eq!(
        crate::settings::read_settings().chain_id,
        crate::policy::BASE_MAINNET_ID
    );

    // 봉인이 사라진 상태에서 현재 설정이 유효하면 현재 설정의 체인을 유지한다.
    fs::remove_file(dir.0.join("seal.json")).unwrap();
    let check = seal_check();
    assert_eq!(check.reset_chain_id, crate::policy::BASE_MAINNET_ID);

    // 봉인도 없고 설정도 손상됐으면 기본 체인(Base Sepolia)으로 떨어진다.
    fs::write(
        dir.0.join("settings.json"),
        serde_json::json!({"chain_id": crate::policy::BASE_MAINNET_ID, "single_usdc": "-1"})
            .to_string(),
    )
    .unwrap();
    let check = seal_check();
    assert_eq!(check.reset_chain_id, crate::policy::BASE_SEPOLIA_ID);
}

#[test]
fn v092_existing_seals_load_and_reseal_across_all_three_autopay_modes() {
    use crate::settings::{get_settings, save_settings_edit, set_settings, SettingsEdit};

    let _serial = finance::TEST_GATE.blocking_lock();
    let modes: [(&str, &str, &str, bool); 3] = [
        ("off", "0", "0", false),
        ("synced", "5", "20", true),
        ("lower-cap", "1", "4", true),
    ];

    for (label, auto_single, auto_daily, expect_verify_prompt) in modes {
        let dir = test_dir::use_temp(&format!("seal-v092-{label}"));
        wallet::fixture_wallet();
        let chain = crate::settings::read_settings().chain_id;
        let chain_key = chain.to_string();

        // v0.9.2 봉인 상태 구성: settings.json + 서명된 seal.json (Units 스키마·해시 무변경).
        let mut s = get_settings();
        s.single_usdc = "5".into();
        s.daily_usdc = "20".into();
        s.auto_approve_usdc = auto_single.into();
        s.auto_daily_usdc = auto_daily.into();
        if let Some(lim) = s.limits_by_chain.get_mut(&chain_key) {
            lim.single_usdc = "5".into();
            lim.daily_usdc = "20".into();
            lim.auto_approve_usdc = auto_single.into();
            lim.auto_daily_usdc = auto_daily.into();
        }
        set_settings(s, Some("pw".into())).unwrap();
        let before = read_record();
        let raw_seal = fs::read_to_string(dir.0.join("seal.json")).unwrap();
        if auto_daily == "0" {
            assert!(
                !raw_seal.contains("auto_daily_usdc"),
                "자율 꺼짐 봉인은 auto_daily_usdc 키를 생략해 기존 해시를 유지해야 한다"
            );
        } else {
            assert!(raw_seal.contains("auto_daily_usdc"));
        }

        // 콜드 재시작 시뮬레이션: 기존 v0.9.2 봉인이 변조/오류 없이 로드되어야 한다.
        crate::session::clear();
        crate::seal::restart_for_test();
        let check = seal_check();
        assert_eq!(check.state, SealState::Unverified, "{label}");
        assert!(check.items.is_empty(), "{label}: {:?}", check.items.len());
        let cold_status = crate::session::session_status();
        assert_eq!(
            cold_status.verification_required, expect_verify_prompt,
            "{label}"
        );
        assert!(!cold_status.daily_limit_required, "{label}");

        // 비밀번호 검증 후 기존 한도 3종이 손실 없이 복원된다.
        let keys = wallet::storage::unlock_verified("pw").unwrap();
        let policy = gate::VerifiedPolicy::verify(&keys).unwrap();
        assert_eq!(seal_check().state, SealState::Ok, "{label}");
        assert_eq!(policy.limits.single_usdc, "5", "{label}");
        assert_eq!(policy.limits.daily_usdc, "20", "{label}");
        assert_eq!(policy.limits.auto_approve_usdc, auto_single, "{label}");
        assert_eq!(policy.limits.auto_daily_usdc, auto_daily, "{label}");
        let verified_status = serde_json::to_value(crate::session::session_status()).unwrap();
        assert_eq!(verified_status["auto_limit"], auto_single, "{label}");
        assert_eq!(verified_status["auto_daily_limit"], auto_daily, "{label}");

        // 모드별 재봉인 시나리오 검증.
        match label {
            "off" => {
                // 자율 켜기(전역 5/20 동기화) → 재봉인 → 다시 끄기(0/0) → auto_daily_usdc 생략 복원.
                let mut form = get_settings();
                form.auto_approve_usdc = "5".into();
                form.auto_daily_usdc = "20".into();
                form.limits_by_chain
                    .get_mut(&chain_key)
                    .unwrap()
                    .auto_approve_usdc = "5".into();
                form.limits_by_chain
                    .get_mut(&chain_key)
                    .unwrap()
                    .auto_daily_usdc = "20".into();
                save_settings_edit(
                    SettingsEdit {
                        form,
                        changed: vec![
                            format!("limits:{chain}:auto_approve_usdc"),
                            format!("limits:{chain}:auto_daily_usdc"),
                        ],
                        base_chain_id: chain,
                    },
                    Some("pw".into()),
                )
                .unwrap();
                let on_rec = read_record();
                assert_eq!(on_rec.seq, before.seq + 1);
                assert_eq!(
                    on_rec.snapshot.settings.limits_by_chain.get(chain).unwrap().auto_daily_usdc.as_deref(),
                    Some("20000000")
                );
                let mut off = get_settings();
                off.auto_approve_usdc = "0".into();
                off.auto_daily_usdc = "0".into();
                off.limits_by_chain
                    .get_mut(&chain_key)
                    .unwrap()
                    .auto_approve_usdc = "0".into();
                off.limits_by_chain
                    .get_mut(&chain_key)
                    .unwrap()
                    .auto_daily_usdc = "0".into();
                save_settings_edit(
                    SettingsEdit {
                        form: off,
                        changed: vec![
                            format!("limits:{chain}:auto_approve_usdc"),
                            format!("limits:{chain}:auto_daily_usdc"),
                        ],
                        base_chain_id: chain,
                    },
                    Some("pw".into()),
                )
                .unwrap();
                let off_rec = read_record();
                assert_eq!(off_rec.seq, before.seq + 2);
                assert_eq!(
                    off_rec.snapshot.settings.limits_by_chain.get(chain).unwrap().auto_daily_usdc,
                    None
                );
                assert_eq!(seal_check().state, SealState::Ok);
            }
            "synced" => {
                // 전역+자율 동기화 상향(10/40) 재봉인 검증.
                let mut form = get_settings();
                form.single_usdc = "10".into();
                form.daily_usdc = "40".into();
                form.auto_approve_usdc = "10".into();
                form.auto_daily_usdc = "40".into();
                let lim = form.limits_by_chain.get_mut(&chain_key).unwrap();
                lim.single_usdc = "10".into();
                lim.daily_usdc = "40".into();
                lim.auto_approve_usdc = "10".into();
                lim.auto_daily_usdc = "40".into();
                save_settings_edit(
                    SettingsEdit {
                        form,
                        changed: vec![
                            format!("limits:{chain}:single_usdc"),
                            format!("limits:{chain}:daily_usdc"),
                            format!("limits:{chain}:auto_approve_usdc"),
                            format!("limits:{chain}:auto_daily_usdc"),
                        ],
                        base_chain_id: chain,
                    },
                    Some("pw".into()),
                )
                .unwrap();
                assert_eq!(read_record().seq, before.seq + 1);
                let next = gate::VerifiedPolicy::verify(&keys).unwrap();
                assert_eq!(
                    (
                        next.limits.single_usdc.as_str(),
                        next.limits.daily_usdc.as_str(),
                        next.limits.auto_approve_usdc.as_str(),
                        next.limits.auto_daily_usdc.as_str(),
                    ),
                    ("10", "40", "10", "40")
                );
            }
            "lower-cap" => {
                // 무관한 설정 변경 재봉인 시 기존 별도 소액 상한(1/4) 보존 + 열린 세션 축소 재봉인 검증.
                let mut form = get_settings();
                form.notify_auto = false;
                save_settings_edit(
                    SettingsEdit {
                        form,
                        changed: vec!["notify_auto".into()],
                        base_chain_id: chain,
                    },
                    Some("pw".into()),
                )
                .unwrap();
                assert_eq!(read_record().seq, before.seq + 1);
                let kept = gate::VerifiedPolicy::verify(&keys).unwrap();
                assert_eq!(
                    (
                        kept.limits.auto_approve_usdc.as_str(),
                        kept.limits.auto_daily_usdc.as_str(),
                    ),
                    ("1", "4")
                );
                crate::session::unlock_for_test().unwrap();
                let mut tighten = get_settings();
                tighten.auto_approve_usdc = "0.5".into();
                tighten.auto_daily_usdc = "2".into();
                let lim = tighten.limits_by_chain.get_mut(&chain_key).unwrap();
                lim.auto_approve_usdc = "0.5".into();
                lim.auto_daily_usdc = "2".into();
                save_settings_edit(
                    SettingsEdit {
                        form: tighten,
                        changed: vec![
                            format!("limits:{chain}:auto_approve_usdc"),
                            format!("limits:{chain}:auto_daily_usdc"),
                        ],
                        base_chain_id: chain,
                    },
                    None,
                )
                .unwrap();
                assert_eq!(read_record().seq, before.seq + 2);
                let tighter = gate::VerifiedPolicy::verify(&keys).unwrap();
                assert_eq!(
                    (
                        tighter.limits.auto_approve_usdc.as_str(),
                        tighter.limits.auto_daily_usdc.as_str(),
                    ),
                    ("0.5", "2")
                );
                crate::session::clear();
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn seal_accept_rejects_invalid_autopay_limits_on_either_chain() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("seal-accept-limits");
    wallet::fixture_wallet();

    // 1) 테스트넷 전역 한도 0(무제한) + 자율 결제 켜짐 → 외부 변경 수용 거부
    let mut s = crate::settings::read_settings();
    s.chain_id = crate::policy::BASE_SEPOLIA_ID;
    s.single_usdc = "0".into();
    s.daily_usdc = "20".into();
    s.auto_approve_usdc = "1".into();
    s.auto_daily_usdc = "2".into();
    s.limits_by_chain
        .insert(crate::policy::BASE_SEPOLIA_ID.to_string(), s.top_limits());
    snapshot::write_settings(&s).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Changed);
    assert!(!check.can_accept);
    assert!(seal_accept("pw".into(), check.digest.unwrap()).is_err());

    // 2) 활성 체인의 자율 건당 > 전역 건당 → 수용 거부
    let mut over = crate::settings::read_settings();
    over.chain_id = crate::policy::BASE_SEPOLIA_ID;
    over.single_usdc = "5".into();
    over.daily_usdc = "20".into();
    over.auto_approve_usdc = "6".into();
    over.auto_daily_usdc = "10".into();
    over.limits_by_chain.insert(
        crate::policy::BASE_SEPOLIA_ID.to_string(),
        over.top_limits(),
    );
    snapshot::write_settings(&over).unwrap();
    let check = seal_check();
    assert!(!check.can_accept);
    assert!(seal_accept("pw".into(), check.digest.unwrap()).is_err());

    // 3) 비활성 체인(메인넷)에 자율 하루 한도 누락(auto > 0, auto_daily = 0) 주입 → 수용 거부
    let mut inactive = crate::settings::read_settings();
    inactive.chain_id = crate::policy::BASE_SEPOLIA_ID;
    inactive.single_usdc = "5".into();
    inactive.daily_usdc = "20".into();
    inactive.auto_approve_usdc = "1".into();
    inactive.auto_daily_usdc = "2".into();
    inactive.limits_by_chain.insert(
        crate::policy::BASE_SEPOLIA_ID.to_string(),
        inactive.top_limits(),
    );
    let main_lim = inactive
        .limits_by_chain
        .get_mut(&crate::policy::BASE_MAINNET_ID.to_string())
        .unwrap();
    main_lim.auto_approve_usdc = "1".into();
    main_lim.auto_daily_usdc = "0".into();
    snapshot::write_settings(&inactive).unwrap();
    let check = seal_check();
    assert!(!check.can_accept);
    assert!(seal_accept("pw".into(), check.digest.unwrap()).is_err());

    // 4) 기존 서명 봉인에 보존된 비활성 체인 레거시 자율 조합은 무관한 변경 수용 시 계속 허용된다.
    let _legacy_dir = test_dir::use_temp("seal-accept-preserved-legacy");
    wallet::fixture_legacy_wallet();
    let legacy = crate::settings::Settings {
        chain_id: crate::policy::BASE_SEPOLIA_ID,
        auto_approve_usdc: "1".into(),
        auto_daily_usdc: "0".into(),
        ..Default::default()
    };
    crate::settings::save_settings(&legacy).unwrap();
    let init = seal_check();
    assert_eq!(init.state, SealState::Uninitialized);
    assert_eq!(
        seal_initialize("pw".into(), init.digest.unwrap())
            .unwrap()
            .state,
        SealState::Ok
    );
    let mut edited = crate::settings::read_settings();
    edited.notify_auto = !edited.notify_auto;
    snapshot::write_settings(&edited).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Changed);
    assert!(check.can_accept);
    assert_eq!(
        seal_accept("pw".into(), check.digest.unwrap())
            .unwrap()
            .state,
        SealState::Ok
    );
}
