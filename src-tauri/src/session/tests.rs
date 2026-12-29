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
            test_dir: crate::store::test_dir::get(),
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
    settings.auto_daily_usdc = "4".into();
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
    let trust = |req: &crate::ipc::PaymentRequest| {
        let permit = FINANCE_GATE
            .try_enter(crate::finance::FinanceOp::ManualSend)
            .unwrap();
        let keys = crate::wallet::unlock_verified("pw").unwrap();
        let policy = VerifiedPolicy::for_payment(&keys).unwrap();
        crate::trusted::after_payment_explicit(&permit, &policy, &keys, req);
    };
    // 같은 수취 주소라도 다른 origin을 허용한 쌍은 이 요청을 자율 승인하지 않는다.
    let mut other: crate::ipc::PaymentRequest = serde_json::from_value(req.clone()).unwrap();
    other.resource = "https://other.example/pay".into();
    trust(&other);
    assert!(!session_status().unlocked);
    assert!(!crate::trusted::is_trusted_for_owner(chain, &owner, payee));
    unlock_for_test().unwrap();
    assert_eq!(
        auto_approve_payment("1234".into()).await.err().as_deref(),
        Some(NEEDS_PASSWORD)
    );
    trust(&crate::ipc::live_request().unwrap());
    // 허용 목록을 넓히면 열린 세션은 끝난다.
    assert!(!session_status().unlocked);
    assert!(crate::trusted::is_trusted_seller(
        "https://session.example/other-path".into(),
        payee.into()
    ));
    unlock_for_test().unwrap();
    let status = serde_json::to_value(session_status()).unwrap();
    assert_eq!(status["auto_daily_limit"], "4");
    assert_eq!(status["auto_spent_today"], "0");
    let result = auto_approve_payment("1234".into()).await.unwrap();
    assert_eq!(result.status, "approved");
    assert!(result.x402.is_none());
    let delivered: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.0.join("payment_result.json")).unwrap()).unwrap();
    assert_eq!(delivered["x402"]["authorization"]["from"], w.address);
    assert!(dir.0.join("payment_result.json").exists());
    assert!(!FINANCE_GATE.is_busy());
    let status = serde_json::to_value(session_status()).unwrap();
    assert_eq!(status["auto_spent_today"], "1");
    let rows = crate::history::get_history(None).unwrap();
    assert!(rows[0].auto);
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
    form.auto_daily_usdc = "2".into();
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
    let _dir = crate::store::test_dir::use_temp("session-cold");
    crate::wallet::fixture_wallet();
    let mut settings = crate::settings::get_settings();
    settings.auto_approve_usdc = "1".into();
    settings.auto_daily_usdc = "1".into();
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    // 프로세스 재시작: 디스크 파일과 키체인 기준은 유지하고 실행 중 메모리 상태만 비운다.
    clear();
    crate::seal::restart_for_test();
    let status = session_status();
    assert!(status.verification_required);
    assert!(!status.daily_limit_required);
    assert!(!status.unlocked);
    assert_eq!(status.auto_limit, "0");
    unlock_for_test().unwrap();
    let status = session_status();
    assert!(status.unlocked && !status.verification_required && !status.daily_limit_required);
    assert_eq!(status.auto_limit, "1");
    clear();
}

#[test]
fn cold_start_exposes_daily_limit_notice_for_v08_seal_without_auto_daily() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("session-cold-v08");
    crate::wallet::fixture_legacy_wallet();
    // v0.8 봉인 직후(auto_approve_usdc > 0, auto_daily_usdc 없음) 상태를 레거시 초기화 경로로 구성한다.
    let s = crate::settings::Settings {
        auto_approve_usdc: "1".into(),
        auto_daily_usdc: "0".into(),
        ..Default::default()
    };
    crate::settings::save_settings(&s).unwrap();
    let check = crate::seal::commands::seal_check();
    assert_eq!(check.state, crate::seal::diff::SealState::Uninitialized);
    assert_eq!(
        crate::seal::commands::seal_initialize("pw".into(), check.digest.unwrap())
            .unwrap()
            .state,
        crate::seal::diff::SealState::Ok
    );
    clear();
    crate::seal::restart_for_test();
    let status = session_status();
    assert!(!status.verification_required);
    assert!(status.daily_limit_required);
    assert!(!status.unlocked);
    assert_eq!(status.auto_limit, "0");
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
    settings.auto_daily_usdc = "1".into();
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
        settings.auto_daily_usdc = "1".into();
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

#[tokio::test]
async fn open_project_over_budget_or_unapproved_seller_never_falls_back_to_global_autopay() {
    use crate::agents::ensure_key;
    use crate::policy::{request_message, AgentSig};
    use alloy::signers::SignerSync;

    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("autopay-project-no-fallback");
    let w = crate::wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    let chain = active_chain().chain_id;
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);

    // 전역 자율 한도를 넉넉히(5 / 20, 허용 판매자 제한 해제) 열어 폴백 취약점이 있으면 자동 승인되게 구성한다.
    let mut s = crate::settings::get_settings();
    s.auto_trusted_only = false;
    s.single_usdc = "5".into();
    s.daily_usdc = "20".into();
    s.auto_approve_usdc = "5".into();
    s.auto_daily_usdc = "20".into();
    s.notify_auto = false;
    crate::settings::set_settings(s, Some("pw".into())).unwrap();

    ensure_key("claude-code", Some("pw".into())).unwrap();
    let key_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.0.join("agents/claude-code.key")).unwrap(),
    )
    .unwrap();
    let signer: alloy::signers::local::PrivateKeySigner =
        key_json["secret"].as_str().unwrap().parse().unwrap();
    let agent_addr = alloy::primitives::hex::encode_prefixed(signer.address().as_slice());

    unlock_for_test().unwrap();
    let seller_ok = "https://approved.example";
    let payee = "0x4444444444444444444444444444444444444444";

    // 열린 프로젝트 예산 1 USDC(이미 0.8 USDC 사용) 구성.
    let session_tag = crate::project::session_tag();
    let facts = crate::project::Facts {
        agent: "claude-code",
        agent_address: &agent_addr,
        project: "audit-proj",
        kind: "x402",
        token: "USDC",
        chain_id: chain,
        from: &w.address,
        seller: seller_ok,
        taint_clean: true,
        amount: U256::from(800_000u64),
    };
    crate::agent_spend::update(&owner, chain, |o, clock| {
        crate::project::open_or_raise(
            o,
            &facts,
            U256::from(1_000_000u64),
            "r0",
            clock,
            &session_tag,
        )
    })
    .await
    .unwrap();

    let write_signed = |id: &str, amount: &str, resource: &str| {
        let mut req: crate::ipc::PaymentRequest = serde_json::from_value(serde_json::json!({
            "id": id,
            "token": "USDC",
            "to": payee,
            "amount": amount,
            "memo": "",
            "created": now_secs(),
            "kind": "x402",
            "resource": resource,
            "chain_id": chain,
            "account": 0,
            "from": w.address,
            "taint_checked": true,
            "tainted_from": "",
            "project": "audit-proj",
        }))
        .unwrap();
        let sig = signer
            .sign_message_sync(&request_message(&crate::agents::fields(&req)))
            .unwrap();
        req.agent_sig = Some(AgentSig {
            id: "claude-code".into(),
            address: agent_addr.clone(),
            sig: alloy::primitives::hex::encode_prefixed(sig.as_bytes()),
        });
        crate::store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    };

    // 1) 프로젝트 남은 예산(0.2)을 초과하는 0.5 요청 → 전역 자율로 폴백 금지(NEEDS_PASSWORD).
    write_signed("overbudget1", "0.5", "https://approved.example/pay");
    assert_eq!(
        auto_approve_payment("overbudget1".into()).await.err().as_deref(),
        Some(NEEDS_PASSWORD)
    );
    // 2) 미승인 판매자의 0.1 요청 → 전역 자율로 폴백 금지(NEEDS_PASSWORD).
    write_signed("badseller1", "0.1", "https://unapproved.example/pay");
    assert_eq!(
        auto_approve_payment("badseller1".into()).await.err().as_deref(),
        Some(NEEDS_PASSWORD)
    );
    let snap = crate::agent_spend::snapshot(&owner, chain).unwrap();
    let key = crate::project::project_key("claude-code", &w.address, "audit-proj");
    assert_eq!(snap.projects[&key].spent, "800000");
    clear();
}

mod route {
    use super::super::autopay::{decide_auto_route, effective_auto_caps, trusted_match, AutoFacts};
    use crate::ipc::risk::{Risk, RiskReport, UnverifiedField};
    use crate::ipc::PaymentRequest;
    use crate::policy::TrustedSeller;
    use alloy::primitives::U256;

    const PAY: &str = "0x4444444444444444444444444444444444444444";
    const ORIGIN: &str = "https://data.example";

    fn req(kind: &str, resource: &str, to: &str) -> PaymentRequest {
        serde_json::from_value(serde_json::json!({
            "id":"r1", "token":"USDC", "to":to, "amount":"0.5", "memo":"", "created":1,
            "kind":kind, "resource":resource, "taint_checked":true, "tainted_from":""
        }))
        .unwrap()
    }

    fn report(risks: Vec<Risk>) -> RiskReport {
        RiskReport {
            review_id: String::new(),
            request_digest: String::new(),
            risks,
        }
    }

    fn u(v: u64) -> U256 {
        U256::from(v)
    }

    struct Case {
        req: PaymentRequest,
        report: RiskReport,
        amount: u64,
        spent: u64,
        per_tx: u64,
        daily: u64,
        trusted: Vec<String>,
        sellers: Vec<TrustedSeller>,
        trusted_only: bool,
        mandate: Option<Option<&'static str>>,
    }

    impl Case {
        fn x402() -> Self {
            Self {
                req: req("x402", "https://data.example/q?x=1", PAY),
                report: report(vec![]),
                amount: 500_000,
                spent: 0,
                per_tx: 1_000_000,
                daily: 3_000_000,
                trusted: vec![],
                sellers: vec![TrustedSeller::normalize(ORIGIN, PAY).unwrap()],
                trusted_only: true,
                mandate: None,
            }
        }

        fn run(&self) -> Result<U256, ()> {
            decide_auto_route(&AutoFacts {
                req: &self.req,
                report: &self.report,
                amount: u(self.amount),
                per_tx: u(self.per_tx),
                daily: u(self.daily),
                spent_today: u(self.spent),
                trusted: &self.trusted,
                sellers: &self.sellers,
                trusted_only: self.trusted_only,
                mandate_auto: self.mandate,
            })
        }
    }

    #[test]
    fn x402_trust_is_the_origin_and_pay_to_pair() {
        let base = Case::x402();
        assert_eq!(base.run(), Ok(u(3_000_000)));
        // 같은 수취 주소라도 origin이 다르면 허용 판매자가 아니다.
        let mut other = Case::x402();
        other.req = req("x402", "https://evil.example/q", PAY);
        assert!(other.run().is_err());
        other.trusted_only = false;
        assert!(other.run().is_ok());
        // 같은 origin이라도 수취 주소가 바뀌면 허용 쌍이 아니고, 바뀐 주소 경고가 있으면 항상 사람 승인이다.
        let mut moved = Case::x402();
        let new_pay = "0x5555555555555555555555555555555555555555";
        moved.req = req("x402", "https://data.example/q", new_pay);
        assert!(moved.run().is_err());
        moved.trusted_only = false;
        moved.report = report(vec![Risk::PayToChanged {
            host: "data.example".into(),
            known: vec![PAY.into()],
            more: 0,
        }]);
        assert!(moved.run().is_err());
        // 송금은 받는 주소 목록을 쓴다.
        let mut transfer = Case::x402();
        transfer.req = req("transfer", "", PAY);
        assert!(transfer.run().is_err());
        transfer.trusted = vec![PAY.into()];
        assert!(transfer.run().is_ok());
    }

    #[test]
    fn internationalized_domains_never_autopay() {
        let mut idn = Case::x402();
        idn.req = req("x402", "https://xn--80ak6aa92e.com/pay", PAY);
        idn.trusted_only = false;
        assert!(trusted_match(&idn.req, &[], &[]).is_err());
        assert!(idn.run().is_err());
        // 유니코드 호스트는 URL 파서가 Punycode로 바꾸므로 같은 규칙으로 막힌다.
        let mut unicode = Case::x402();
        unicode.req = req("x402", "https://\u{0430}pple.com/pay", PAY);
        unicode.trusted_only = false;
        assert!(unicode.run().is_err());
    }

    #[test]
    fn global_and_agent_limits_combine_to_the_smaller_cap() {
        let mut c = Case::x402();
        c.per_tx = 0;
        assert!(c.run().is_err());
        c.per_tx = 1_000_000;
        c.daily = 0;
        assert!(c.run().is_err());
        c.daily = 3_000_000;
        c.amount = 1_000_001;
        assert!(c.run().is_err());
        // 자율 하루 한도는 오늘 자율 사용액과 합쳐 본다.
        c.amount = 500_000;
        c.spent = 2_600_000;
        assert!(c.run().is_err());
        c.spent = 2_500_000;
        assert!(c.run().is_ok());
        c.spent = 0;
        // AI 예산이 있으면 자율 건당 한도가 있어야 하고 min(전역, AI)를 쓴다.
        c.mandate = Some(None);
        assert!(c.run().is_err());
        c.mandate = Some(Some("0"));
        assert!(c.run().is_err());
        c.mandate = Some(Some("400000"));
        assert!(c.run().is_err());
        c.mandate = Some(Some("500000"));
        assert!(c.run().is_ok());
        c.mandate = Some(Some("9000000"));
        c.amount = 1_000_001;
        assert!(c.run().is_err());
        // AI 예산 경로는 전역 설정과 관계없이 허용 판매자만 받는다.
        c.amount = 500_000;
        c.trusted_only = false;
        c.req = req("x402", "https://evil.example/q", PAY);
        assert!(c.run().is_err());
    }

    #[test]
    fn rapid_is_relaxed_only_for_allowed_sellers_and_other_risks_always_hold() {
        let rapid = Risk::Rapid { count: 4, mins: 10 };
        let mut c = Case::x402();
        c.report = report(vec![rapid.clone()]);
        assert!(c.run().is_ok());
        c.req = req("x402", "https://evil.example/q", PAY);
        c.trusted_only = false;
        assert!(c.run().is_err());
        for risk in [
            Risk::Tainted {
                source: "https://x.example".into(),
                reason: crate::policy::TaintReason::Body,
            },
            Risk::AmountChanged {
                secs: 1,
                amount: "1".into(),
            },
            Risk::Repeat { secs: 1 },
            Risk::SimilarAddress { matches: vec![] },
            Risk::Unverified {
                what: UnverifiedField::History,
            },
        ] {
            let mut held = Case::x402();
            held.report = report(vec![rapid.clone(), risk.clone()]);
            assert!(held.run().is_err(), "{risk:?}");
        }
        let only_rapid = report(vec![rapid]);
        assert!(crate::ipc::risk::holds_autopay_for(&only_rapid, false));
        assert!(!crate::ipc::risk::holds_autopay_for(&only_rapid, true));
        assert!(!crate::ipc::risk::holds_autopay_for(&report(vec![]), false));
    }

    #[test]
    fn only_usdc_x402_and_transfers_qualify() {
        let mut c = Case::x402();
        c.req.token = "ETH".into();
        assert!(c.run().is_err());
        let mut c = Case::x402();
        c.req.kind = "other".into();
        assert!(c.run().is_err());
    }

    #[test]
    fn effective_auto_caps_enforces_global_limits() {
        assert_eq!(
            effective_auto_caps(u(0), u(20), u(5), u(10)),
            None,
            "전역 건당 0(무제한)은 자율 차단"
        );
        assert_eq!(
            effective_auto_caps(u(5), u(0), u(5), u(10)),
            None,
            "전역 일일 0(무제한)은 자율 차단"
        );
        assert_eq!(
            effective_auto_caps(u(5), u(20), u(10), u(30)),
            Some((u(5), u(20))),
            "자율 한도는 전역 한도로 클램프"
        );
        assert_eq!(
            effective_auto_caps(u(5), u(20), u(2), u(8)),
            Some((u(2), u(8)))
        );
    }
}
