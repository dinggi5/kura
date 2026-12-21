use super::*;
use crate::{
    chain::active_chain,
    wallet::{decrypt_wallet, identity::verify_encrypted_and_derive},
};

// USDC 결제이고 한도(>0) 이하일 때만 자율 승인을 허용한다.
#[test]
fn within_auto_limit_gating() {
    let one = U256::from(1_000_000u64);
    let two = U256::from(2_000_000u64);
    assert!(within_auto_limit("USDC", one, two));
    assert!(within_auto_limit("USDC", two, two));
    assert!(!within_auto_limit("USDC", two, one));
    assert!(!within_auto_limit("USDC", one, U256::ZERO));
    assert!(!within_auto_limit("ETH", one, two));
}

// 자동 잠금(분) 초 환산 및 파싱 실패 시 기본값(30분) 폴백을 검증한다.
#[test]
fn auto_lock_secs_converts_minutes() {
    let mut s = Settings {
        auto_lock_mins: "30".into(),
        ..Default::default()
    };
    assert_eq!(auto_lock_secs(&s), 1800);
    s.auto_lock_mins = "0".into();
    assert_eq!(auto_lock_secs(&s), 0);
    s.auto_lock_mins = "쓰레기".into();
    assert_eq!(auto_lock_secs(&s), 1800);
}

#[test]
fn invalidation_between_decryption_and_storage_discards_the_key() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("session-invalidation");
    let w = crate::wallet::fixture_wallet();
    clear();
    for event in ["lock", "blur", "wallet"] {
        let (session_epoch, wallet_epoch) = unlock_epochs().unwrap();
        let mnemonic = decrypt_wallet(&w, "pw").unwrap();
        let (root_owner, _) = verify_encrypted_and_derive(&mnemonic, &w, 0).unwrap();
        let key = SessionKey {
            fingerprint: w.fingerprint(),
            session_epoch,
            wallet_epoch,
            root_owner,
            mnemonic,
            last_active: Instant::now(),
            idle: 60,
        };
        match event {
            "lock" => {
                FINANCE_GATE.set_emergency_locked(true);
            }
            "blur" => clear(),
            _ => {
                let permit = crate::finance::wallet_mutation().unwrap();
                FINANCE_GATE.bump_wallet_epoch(&permit);
            }
        }
        let result = store_session(key);
        FINANCE_GATE.set_emergency_locked(false);
        assert!(result.is_err());
        assert!(SESSION.lock().unwrap().is_none());
    }
}

#[test]
fn idle_expiry_seen_by_a_check_ends_the_session_generation() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("session-idle-check");
    let _wallet = crate::wallet::fixture_wallet();
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    let epoch = FINANCE_GATE.session_epoch();
    assert!(is_live(epoch));
    {
        let mut g = SESSION.lock().unwrap();
        let key = g.as_mut().unwrap();
        key.idle = 60;
        key.last_active -= std::time::Duration::from_secs(60);
    }
    assert!(!is_live(epoch));
    assert!(SESSION.lock().unwrap().is_none());
    assert_ne!(FINANCE_GATE.session_epoch(), epoch);
}

#[test]
fn clear_waits_for_a_release_in_progress() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let release = release_guard();
    let epoch = FINANCE_GATE.session_epoch();
    let locking = std::thread::spawn(clear);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(FINANCE_GATE.session_epoch(), epoch);
    drop(release);
    locking.join().unwrap();
    assert_ne!(FINANCE_GATE.session_epoch(), epoch);
}

#[test]
fn idle_boundary_and_wallet_replacement_invalidate_session() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("session-idle");
    let mut wallet = crate::wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    {
        let mut g = SESSION.lock().unwrap();
        let key = g.as_mut().unwrap();
        assert!(key.valid(
            &owner,
            key.last_active + std::time::Duration::from_secs(59),
            60
        ));
        assert!(!key.valid(
            &owner,
            key.last_active + std::time::Duration::from_secs(60),
            60
        ));
        key.last_active -= std::time::Duration::from_secs(60);
    }
    let epoch = FINANCE_GATE.session_epoch();
    assert!(session_signer(&owner, 60).is_none());
    assert!(FINANCE_GATE.validate_session(epoch).is_err());
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    assert!(session_signer(&owner, 0).is_some());
    wallet.address = "0x1111111111111111111111111111111111111111".into();
    crate::store::write_json(dir.0.join("wallet.enc"), &wallet).unwrap();
    assert!(session_signer(&current_root_owner().unwrap(), 0).is_none());
    assert!(!session_status().unlocked);
}

#[tokio::test]
async fn autopay_requires_bound_settings_and_trust_for_verified_owner() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("session-policy");
    let w = crate::wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    let payee = "0x730c186663d1b340111a50b6b82d8f854c0374ba";
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    let chain = active_chain().chain_id;
    let req = serde_json::json!({
        "id":"1234", "token":"USDC", "amount":"1", "kind":"x402", "memo":"",
        "to":payee, "from":w.address, "created":now_secs(), "chain_id":chain,
        "resource":"https://session.example/pay", "taint_checked":true, "tainted_from":""
    });
    crate::store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    let mut settings = crate::settings::get_settings();
    settings.auto_approve_usdc = "2".into();
    settings.notify_auto = false;
    assert_eq!(
        crate::settings::set_settings(settings.clone(), None).unwrap_err(),
        "SEAL_NEEDS_UNLOCK"
    );
    assert!(session_status().unlocked);
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    assert!(!session_status().unlocked);
    unlock_for_test().unwrap();
    assert_eq!(
        auto_approve_payment("1234".into()).await.err().as_deref(),
        Some(NEEDS_PASSWORD)
    );
    assert!(!dir.0.join("payment_result.json").exists());
    {
        let permit = FINANCE_GATE
            .try_enter(crate::finance::FinanceOp::ManualSend)
            .unwrap();
        let keys = crate::wallet::unlock_verified("pw").unwrap();
        let policy = VerifiedPolicy::for_payment(&keys).unwrap();
        crate::trusted::after_payment(&permit, &policy, &keys, payee);
    }
    assert!(crate::trusted::is_trusted_for_owner(chain, &owner, payee));
    let result = auto_approve_payment("1234".into()).await.unwrap();
    assert_eq!(result.status, "approved");
    assert!(result.x402.is_none());
    let delivered: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.0.join("payment_result.json")).unwrap()).unwrap();
    assert_eq!(delivered["x402"]["authorization"]["from"], w.address);
    assert!(dir.0.join("payment_result.json").exists());
    assert!(!FINANCE_GATE.is_busy());
    let mut tampered = crate::settings::get_settings();
    tampered.wallet_owner = None;
    crate::settings::save_settings(&tampered).unwrap();
    let status = session_status();
    assert!(!status.unlocked);
    assert_eq!(status.auto_limit, "0");
    assert_eq!(
        auto_approve_payment("1234".into()).await.err().as_deref(),
        Some(BLOCKED)
    );
    assert!(SESSION.lock().unwrap().is_none());
}

#[tokio::test]
async fn taint_holds_autopay_and_simulation_rechecks_the_same_request_before_signing() {
    use crate::simulate::tests::{payment_rpc, Reply};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("autopay-recheck");
    let w = crate::wallet::fixture_wallet();
    let path = dir.0.join("payment_request.json");
    let mut req = serde_json::json!({
        "id":"977", "kind":"transfer", "token":"USDC", "amount":"0.23", "memo":"",
        "to":"0xc9459ca244705526b45de70baeaa36ae499746bf", "from":w.address,
        "created":now_secs(), "chain_id":active_chain().chain_id,
        "taint_checked":true, "tainted_from":"https://external.example"
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let mut replaced = req.clone();
    replaced["amount"] = "0.91".into();
    let slot = path.clone();
    let _rpc = payment_rpc(move |r| {
        let count = seen.fetch_add(1, Ordering::SeqCst);
        if count == 0 {
            return Some(Reply::Error("offline"));
        }
        if count == 1 {
            crate::store::write_json(slot.clone(), &replaced).unwrap();
        }
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    unlock_for_test().unwrap();
    let mut form = crate::settings::get_settings();
    form.auto_trusted_only = false;
    form.auto_approve_usdc = "1".into();
    form.notify_auto = false;
    crate::settings::set_settings(form, Some("pw".into())).unwrap();
    unlock_for_test().unwrap();
    crate::store::write_json(path.clone(), &req).unwrap();
    let pay = || auto_approve_payment("977".into());
    assert_eq!(pay().await.err().unwrap(), NEEDS_PASSWORD);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    req["tainted_from"] = "".into();
    crate::store::write_json(path, &req).unwrap();
    let err = pay().await.err().unwrap();
    assert!(err.starts_with("SIMULATION_BLOCKED: "), "{err}");
    assert_eq!(pay().await.err().unwrap(), "REVIEW_CHANGED");
    let spent = serde_json::to_value(crate::limits::get_today_spend().unwrap()).unwrap();
    assert_eq!(
        crate::limits::parse_usdc_nonneg(spent["usdc"].as_str().unwrap(), 6).unwrap(),
        U256::ZERO
    );
    assert_eq!(crate::ipc::live_request().unwrap().amount, "0.91");
    clear();
}

#[test]
fn cold_start_exposes_only_an_unlock_prompt_for_signed_autopay() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let original = crate::store::test_dir::use_temp("session-original");
    crate::wallet::fixture_wallet();
    let mut settings = crate::settings::get_settings();
    settings.auto_approve_usdc = "1".into();
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    let cold = crate::store::test_dir::use_temp("session-cold");
    for file in [
        "wallet.enc",
        "seal.json",
        "settings.json",
        "trusted.json",
        "trusted-8453.json",
    ] {
        std::fs::copy(original.0.join(file), cold.0.join(file)).unwrap();
    }
    let status = session_status();
    assert!(status.verification_required);
    assert!(!status.unlocked);
    assert_eq!(status.auto_limit, "0");
    unlock_for_test().unwrap();
    let status = session_status();
    assert!(status.unlocked && !status.verification_required);
    assert_eq!(status.auto_limit, "1");
    clear();
}

#[tokio::test]
async fn idle_timeout_during_simulation_prevents_commit_release_and_activity() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("autopay-idle");
    let wallet = crate::wallet::fixture_wallet();
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        if r["method"] == "eth_estimateGas" {
            let mut session = SESSION.lock().unwrap();
            session.as_mut().unwrap().last_active -= std::time::Duration::from_secs(61);
        }
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    let mut settings = crate::settings::get_settings();
    settings.auto_lock_mins = "1".into();
    settings.auto_approve_usdc = "1".into();
    settings.auto_trusted_only = false;
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    unlock_for_test().unwrap();
    let epoch = FINANCE_GATE.session_epoch();
    let req = serde_json::json!({
        "id":"212", "kind":"transfer", "token":"USDC", "amount":"0.23", "memo":"",
        "to":"0xc9459ca244705526b45de70baeaa36ae499746bf", "from":wallet.address,
        "created":now_secs(), "chain_id":active_chain().chain_id,
        "taint_checked":true, "tainted_from":""
    });
    crate::store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    let report = crate::ipc::risk::payment_risks("212".into()).unwrap();
    assert!(report.risks.is_empty(), "{:?}", report.risks);
    let expired = GateError::SessionInvalidated.user_message();
    assert_eq!(
        auto_approve_payment("212".into()).await.err().unwrap(),
        expired
    );
    let permit = FINANCE_GATE
        .try_enter(crate::finance::FinanceOp::AutoApproval)
        .unwrap();
    assert_eq!(crate::x402::validate_release(&permit, true), Err(expired));
    assert_eq!(
        FINANCE_GATE.validate_before_commit(&permit, true),
        Err(GateError::SessionInvalidated)
    );
    record_activity(epoch);
    assert!(!is_live(epoch));
    assert!(!dir.0.join(crate::chain::chain_file("spend")).exists());
    clear();
}

#[tokio::test]
async fn autopay_respects_the_active_eth_cap_and_testnet_fallback() {
    use crate::simulate::tests::{payment_rpc, Reply};
    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("autopay-fee");
    let wallet = crate::wallet::fixture_wallet();
    let mut settings = crate::settings::get_settings();
    settings.chain_id = crate::policy::BASE_SEPOLIA_ID;
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    let _rpc = payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        (r["method"] == "eth_maxPriorityFeePerGas").then(|| Reply::Ok("0x30000000000".into()))
    });
    for (id, single_eth) in [("238", "0"), ("239", "0.01")] {
        let mut settings = crate::settings::get_settings();
        settings.single_eth = single_eth.into();
        settings.auto_approve_usdc = "1".into();
        settings.auto_trusted_only = false;
        crate::settings::set_settings(settings, Some("pw".into())).unwrap();
        unlock_for_test().unwrap();
        let req = serde_json::json!({
            "id":id,"kind":"transfer","token":"USDC","amount":"0.1","memo":"",
            "to":"0xab459ca244705526b45de70baeaa36ae499746bf","from":wallet.address,
            "created":now_secs(),"chain_id":active_chain().chain_id,
            "taint_checked":true,"tainted_from":""
        });
        crate::store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
        assert_eq!(
            auto_approve_payment(id.into()).await.err().unwrap(),
            "REVIEW_CHANGED"
        );
        assert!(!dir.0.join(crate::chain::chain_file("spend")).exists());
    }
    clear();
}
