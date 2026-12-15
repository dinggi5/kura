use super::*;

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
    let other = WalletOwner::parse("0x1111111111111111111111111111111111111111").unwrap();
    let payee = "0x2222222222222222222222222222222222222222";
    unlock(Zeroizing::new("pw".into()), unlock_epochs().unwrap()).unwrap();
    let chain = active_chain().chain_id;
    let req = serde_json::json!({
        "id":"1234", "token":"USDC", "amount":"1", "kind":"x402", "memo":"",
        "to":payee, "from":w.address, "created":now_secs(), "chain_id":chain
    });
    crate::store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    let mut settings = Settings {
        chain_id: chain,
        auto_approve_usdc: "2".into(),
        auto_trusted_only: false,
        notify_auto: false,
        ..Settings::default()
    };
    for binding in [None, Some(other.to_string())] {
        settings.wallet_owner = binding;
        crate::settings::save_settings(&settings).unwrap();
        assert_eq!(
            auto_approve_payment("1234".into()).await.err().as_deref(),
            Some(NEEDS_PASSWORD)
        );
    }
    settings.wallet_owner = Some(owner.to_string());
    settings.auto_trusted_only = true;
    crate::settings::save_settings(&settings).unwrap();
    crate::trusted::trust_addr_for_owner(chain, &other, payee).unwrap();
    assert_eq!(
        auto_approve_payment("1234".into()).await.err().as_deref(),
        Some(NEEDS_PASSWORD)
    );
    assert!(!dir.0.join("payment_result.json").exists());
    crate::trusted::trust_addr_for_owner(chain, &owner, payee).unwrap();
    let result = auto_approve_payment("1234".into()).await.unwrap();
    assert_eq!(result.status, "approved");
    assert_eq!(result.x402.unwrap().authorization.from, w.address);
    assert!(dir.0.join("payment_result.json").exists());
    assert!(!FINANCE_GATE.is_busy());
    clear();
}
