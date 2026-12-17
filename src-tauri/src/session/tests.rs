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
            last_active: now_secs(),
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
fn idle_boundary_and_wallet_replacement_invalidate_session() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("session-idle");
    let mut wallet = crate::wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    {
        let mut g = SESSION.lock().unwrap();
        let key = g.as_mut().unwrap();
        assert!(key.valid(&owner, key.last_active + 59, 60));
        assert!(!key.valid(&owner, key.last_active + 60, 60));
        key.last_active = now_secs() - 60;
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
    crate::settings::set_settings(settings, None).unwrap();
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
    assert_eq!(result.x402.unwrap().authorization.from, w.address);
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
    crate::settings::set_settings(form, None).unwrap();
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
