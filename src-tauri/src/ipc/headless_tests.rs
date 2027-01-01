use super::headless::{handle_headless_request, visible};
use super::watchdog::{capabilities, watch_tick, TickIn, WatchState};
use super::PaymentRequest;
use crate::agents::{ensure_key, Verdict};
use crate::chain::active_chain;
use crate::finance::FINANCE_GATE;
use crate::policy::{
    read_attempt_at, request_message, worker::HEADLESS_BLOCKED_PREFIX,
    worker::HEADLESS_PAUSED_LOCKED_PREFIX, AgentSig, AttemptRecord, WORKER_AGENT_ID,
};
use crate::session::{try_headless_auto, HeadlessOutcome};
use crate::store::{now_secs, test_dir};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use std::path::Path;

const PAYEE: &str = "0x4444444444444444444444444444444444444444";
const ORIGIN: &str = "https://worker.example";

struct Env {
    dir: test_dir::Guard,
    from: String,
    worker: PrivateKeySigner,
}

fn agent_signer(dir: &Path, id: &str) -> PrivateKeySigner {
    ensure_key(id, Some("pw".into())).unwrap();
    let raw = std::fs::read_to_string(dir.join(format!("agents/{id}.key"))).unwrap();
    let file: serde_json::Value = serde_json::from_str(&raw).unwrap();
    file["secret"].as_str().unwrap().parse().unwrap()
}

/// 자율 한도(건당 1 · 하루 5, 허용 판매자 한정)와 격리 워커 등록 키를 갖춘 지갑.
fn setup(tag: &str) -> Env {
    let dir = test_dir::use_temp(tag);
    let wallet = crate::wallet::fixture_wallet();
    let mut s = crate::settings::get_settings();
    s.single_usdc = "5".into();
    s.daily_usdc = "20".into();
    s.auto_approve_usdc = "1".into();
    s.auto_daily_usdc = "5".into();
    s.auto_trusted_only = true;
    s.notify_auto = false;
    crate::settings::set_settings(s, Some("pw".into())).unwrap();
    let worker = agent_signer(&dir.0, WORKER_AGENT_ID);
    Env {
        dir,
        from: wallet.address,
        worker,
    }
}

fn mandate(auto_per_tx: &str) {
    crate::agents::view::set_mandate(
        WORKER_AGENT_ID.into(),
        Some("pw".into()),
        "10".into(),
        "5".into(),
        vec![ORIGIN.into()],
        30,
        false,
        Some(auto_per_tx.into()),
    )
    .unwrap();
}

fn unsigned(env: &Env, id: &str, kind: &str, amount: &str) -> PaymentRequest {
    serde_json::from_value(serde_json::json!({
        "id": id, "token": "USDC", "to": PAYEE, "amount": amount, "memo": "",
        "created": now_secs(), "kind": kind,
        "resource": if kind == "x402" { format!("{ORIGIN}/report") } else { String::new() },
        "chain_id": active_chain().chain_id, "account": 0, "from": env.from,
        "taint_checked": true, "tainted_from": "", "headless_auto_only": true,
    }))
    .unwrap()
}

fn sign(mut req: PaymentRequest, signer: &PrivateKeySigner, id: &str) -> PaymentRequest {
    let sig = signer
        .sign_message_sync(&request_message(&crate::agents::fields(&req)))
        .unwrap();
    req.agent_sig = Some(AgentSig {
        id: id.into(),
        address: alloy::primitives::hex::encode_prefixed(signer.address().as_slice()),
        sig: alloy::primitives::hex::encode_prefixed(sig.as_bytes()),
    });
    req
}

fn worker_req(env: &Env, id: &str, kind: &str, amount: &str) -> PaymentRequest {
    sign(
        unsigned(env, id, kind, amount),
        &env.worker,
        WORKER_AGENT_ID,
    )
}

fn post(env: &Env, req: &PaymentRequest) {
    crate::store::write_json(env.dir.0.join("payment_request.json"), req).unwrap();
}

fn attempt(env: &Env, id: &str) -> AttemptRecord {
    read_attempt_at(&env.dir.0, id).unwrap().unwrap()
}

fn slot_gone(env: &Env) -> bool {
    !env.dir.0.join("payment_request.json").exists()
}

/// 요청을 올려 무인 처리한 뒤, 접두사가 붙은 실패로 종결되고 슬롯이 회수됐는지 본다.
async fn expect_rejected(env: &Env, req: PaymentRequest, prefix: &str) -> String {
    post(env, &req);
    handle_headless_request(req.clone()).await;
    let rec = attempt(env, &req.id);
    assert_eq!(rec.status, "failed", "{}", rec.detail);
    assert!(rec.detail.starts_with(prefix), "{}", rec.detail);
    assert!(slot_gone(env));
    rec.detail
}

/// 허용 판매자 목록에 ORIGIN·PAYEE 쌍을 넣는다. 허용 목록을 넓히면 열린 세션은 끝난다.
fn trust_seller(req: &PaymentRequest) {
    let permit = FINANCE_GATE
        .try_enter(crate::finance::FinanceOp::ManualSend)
        .unwrap();
    let keys = crate::wallet::unlock_verified("pw").unwrap();
    let policy = crate::seal::gate::VerifiedPolicy::for_payment(&keys).unwrap();
    crate::trusted::after_payment_explicit(&permit, &policy, &keys, req);
}

#[tokio::test]
async fn locked_session_pauses_and_releases_the_slot() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-locked");
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    crate::session::clear();
    let req = worker_req(&env, "7101", "x402", "0.3");
    expect_rejected(&env, req, HEADLESS_PAUSED_LOCKED_PREFIX).await;
    // 세션 잠김은 차단 내역이 아니다.
    assert!(crate::history::get_history(None).unwrap().is_empty());
}

#[tokio::test]
async fn unmet_policy_blocks_without_paying() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-policy");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    crate::session::unlock_for_test().unwrap();
    // 위임장은 있지만 허용 판매자가 아니다.
    let req = worker_req(&env, "7201", "x402", "0.3");
    expect_rejected(&env, req.clone(), HEADLESS_BLOCKED_PREFIX).await;
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();
    // 위임장 자율 건당 한도(0.5)를 넘는다.
    let over = worker_req(&env, "7202", "x402", "0.8");
    expect_rejected(&env, over, HEADLESS_BLOCKED_PREFIX).await;
    // 긴급 잠금.
    FINANCE_GATE.set_emergency_locked(true);
    let locked = worker_req(&env, "7203", "x402", "0.3");
    let detail = expect_rejected(&env, locked, HEADLESS_BLOCKED_PREFIX).await;
    FINANCE_GATE.set_emergency_locked(false);
    assert!(detail.ends_with(&crate::finance::GateError::EmergencyLocked.user_message()));
    // 차단마다 내역이 한 줄씩만 남는다.
    let rows = crate::history::get_history(None).unwrap();
    assert_eq!(rows.iter().filter(|r| r.status == "blocked").count(), 3);
    crate::session::clear();
}

#[tokio::test]
async fn only_the_registered_worker_may_ask_for_x402_headless() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-agents");
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    let claude = agent_signer(&env.dir.0, "claude-code");
    crate::session::unlock_for_test().unwrap();
    let other = sign(
        unsigned(&env, "7301", "x402", "0.3"),
        &claude,
        "claude-code",
    );
    let keyless = unsigned(&env, "7302", "x402", "0.3");
    let transfer = worker_req(&env, "7303", "transfer", "0.3");
    for req in [other, keyless, transfer] {
        assert!(matches!(
            try_headless_auto(req.clone()).await,
            HeadlessOutcome::RetryLater
        ));
        expect_rejected(&env, req, HEADLESS_BLOCKED_PREFIX).await;
    }
    crate::session::clear();
}

#[test]
fn flipping_the_headless_flag_breaks_the_signature() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let env = setup("headless-flag");
    for signed_as in [true, false] {
        let mut req = unsigned(&env, "7401", "x402", "0.3");
        req.headless_auto_only = signed_as;
        let mut req = sign(req, &env.worker, WORKER_AGENT_ID);
        assert!(matches!(
            crate::agents::verdict(&req),
            Verdict::Registered { .. }
        ));
        req.headless_auto_only = !signed_as;
        assert_eq!(crate::agents::verdict(&req), Verdict::BadSig);
    }
}

#[tokio::test]
async fn worker_within_its_mandate_pays_without_a_prompt() {
    use crate::chain::TransferWithAuthorization;
    use alloy::primitives::{Address, Signature, B256, U256};
    use alloy::sol_types::{eip712_domain, SolStruct};

    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-approved");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    let req = worker_req(&env, "7501", "x402", "0.3");
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();
    post(&env, &req);
    match try_headless_auto(req.clone()).await {
        HeadlessOutcome::Approved(r) => assert_eq!(r.status, "approved"),
        other => panic!("{other:?}"),
    }
    assert!(slot_gone(&env));
    assert!(!super::approval::approval_in_flight());
    let rec = attempt(&env, "7501");
    assert_eq!(rec.status, "approved");
    let pay: crate::x402::X402Payment = serde_json::from_value(rec.x402.unwrap()).unwrap();
    let from: Address = env.from.parse().unwrap();
    assert_eq!(pay.authorization.value, "300000");
    let chain = active_chain();
    let auth = TransferWithAuthorization {
        from,
        to: PAYEE.parse().unwrap(),
        value: U256::from(300_000u64),
        validAfter: pay.authorization.valid_after.parse().unwrap(),
        validBefore: pay.authorization.valid_before.parse().unwrap(),
        nonce: pay.authorization.nonce.parse::<B256>().unwrap(),
    };
    let domain = eip712_domain! {
        name: chain.usdc_eip712_name,
        version: chain.usdc_eip712_version,
        chain_id: chain.chain_id,
        verifying_contract: chain.usdc_address,
    };
    let sig: Signature = pay.signature.parse().unwrap();
    let signer = sig
        .recover_address_from_prehash(&auth.eip712_signing_hash(&domain))
        .unwrap();
    assert_eq!(signer, from);
    let rows = crate::history::get_history(None).unwrap();
    assert!(rows[0].auto);
    crate::session::clear();
}

#[test]
fn headless_requests_stay_off_screen_and_are_announced() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let env = setup("headless-screen");
    assert!(capabilities()
        .iter()
        .any(|c| c == crate::policy::CAPABILITY_HEADLESS_AUTO_V1));
    let req = worker_req(&env, "7601", "x402", "0.3");
    post(&env, &req);
    assert!(super::live_request().is_some());
    assert!(super::visible_request().is_none());
    assert!(visible(Some(req.clone())).is_none());
    let mut human = req.clone();
    human.headless_auto_only = false;
    assert!(visible(Some(human)).is_some());
    // 감시 스레드는 가린 요청을 대기 요청으로 보지 않아 잠든 창을 깨우거나 고정하지 않는다.
    let tick = |live: bool| {
        watch_tick(
            &mut WatchState::default(),
            TickIn {
                now: 1_000,
                front_alive: false,
                live,
                dismissal: crate::tray::Dismissal::No,
                can_beat: true,
            },
        )
    };
    let hidden = tick(super::visible_request().is_some());
    assert!(!hidden.wake && !hidden.resolve_dead && hidden.set_pinned.is_none());
    assert!(tick(true).wake);
}

#[tokio::test]
async fn non_headless_requests_are_left_for_the_human() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-human");
    let mut req = unsigned(&env, "7701", "x402", "0.3");
    req.headless_auto_only = false;
    post(&env, &req);
    handle_headless_request(req).await;
    assert!(!slot_gone(&env));
    assert!(read_attempt_at(&env.dir.0, "7701").unwrap().is_none());
}

#[tokio::test]
async fn seller_outside_the_mandate_is_closed_once_at_reservation() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-reserve");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    // 허용 판매자이지만 위임장 판매자 목록 밖이라 예약 단계에서 거절된다.
    let mut req = unsigned(&env, "7801", "x402", "0.3");
    req.resource = "https://elsewhere.example/report".into();
    let req = sign(req, &env.worker, WORKER_AGENT_ID);
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();
    let detail = expect_rejected(&env, req, HEADLESS_BLOCKED_PREFIX).await;
    assert!(
        detail.contains("[AI 예산 밖]") || detail.contains("AI budget"),
        "{detail}"
    );
    let rows = crate::history::get_history(None).unwrap();
    assert_eq!(rows.iter().filter(|r| r.status == "blocked").count(), 1);
    assert!(!super::approval::approval_in_flight());
    crate::session::clear();
}

#[tokio::test]
async fn interactive_commands_refuse_headless_requests() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-interactive-guard");
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    mandate("0.5");
    let req = worker_req(&env, "7901", "x402", "0.3");
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();
    post(&env, &req);

    // 사람용 승인·자율·거부·조회 커맨드는 모두 무인 요청을 거부해야 한다.
    assert!(super::visible_pending_for_approval(&req.id).is_err());
    assert!(super::approve_with_budget(
        req.id.clone(),
        "pw".into(),
        (None, None, None, None),
        None,
        false,
    )
    .await
    .is_err());
    assert!(crate::session::auto_approve_payment(req.id.clone())
        .await
        .is_err());
    assert!(super::reject_payment(req.id.clone(), None).is_err());
    assert!(super::risk::payment_risks(req.id.clone()).is_err());
    assert!(super::agent_view::get_request_agent(req.id.clone())
        .await
        .is_err());
    assert!(crate::simulate::preview::preview_payment(req.id.clone(), None)
        .await
        .is_err());
    // 슬롯과 시도 기록이 오염되지 않아 무인 핸들러가 정상 처리할 수 있다.
    assert!(!slot_gone(&env));
    assert!(read_attempt_at(&env.dir.0, &req.id).unwrap().is_none());
    crate::session::clear();
}

#[tokio::test]
async fn precheck_does_not_intercept_headless_requests() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-precheck-order");
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    mandate("0.5");
    // 위임장 밖 판매자 + 세션 잠김 조합: precheck가 가로채지 않아야 무인 경로가 접두사와 순서를 지킨다.
    let mut req = unsigned(&env, "7902", "x402", "0.3");
    req.resource = "https://elsewhere.example/report".into();
    let req = sign(req, &env.worker, WORKER_AGENT_ID);
    trust_seller(&req);
    crate::session::clear();
    post(&env, &req);

    super::precheck::refuse_outside();
    assert!(!slot_gone(&env));
    assert!(read_attempt_at(&env.dir.0, &req.id).unwrap().is_none());

    // 세션 잠김 우선순위가 유지돼 HEADLESS_PAUSED_LOCKED 로 종결된다.
    handle_headless_request(req.clone()).await;
    let rec = attempt(&env, &req.id);
    assert_eq!(rec.status, "failed");
    assert!(rec.detail.starts_with(HEADLESS_PAUSED_LOCKED_PREFIX), "{}", rec.detail);
    assert!(slot_gone(&env));

    // 서명 불일치(BadSig)도 precheck가 아닌 무인 경로가 HEADLESS_BLOCKED 로 종결한다.
    let mut bad = worker_req(&env, "7903", "x402", "0.3");
    bad.amount = "0.4".into();
    post(&env, &bad);
    super::precheck::refuse_outside();
    assert!(!slot_gone(&env));
    handle_headless_request(bad.clone()).await;
    let rec = attempt(&env, &bad.id);
    assert!(rec.detail.starts_with(HEADLESS_BLOCKED_PREFIX), "{}", rec.detail);
    assert!(slot_gone(&env));
}

#[tokio::test]
async fn injected_worker_rules_block_even_a_payable_request() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-rules");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    let req = worker_req(&env, "7601", "x402", "0.3");
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();
    post(&env, &req);
    // 앱이 쓴 적 없는(기준점 없는) 규칙 파일은 위임장·자율 한도 안이어도 결제를 막는다.
    std::fs::write(
        env.dir.0.join("worker_rules.json"),
        br#"{"v":1,"paused":false,"rules":[]}"#,
    )
    .unwrap();
    match try_headless_auto(req.clone()).await {
        HeadlessOutcome::Blocked { reason, .. } => {
            assert!(reason.contains("규칙") || reason.contains("rules"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(read_attempt_at(&env.dir.0, "7601").unwrap().is_none());
    crate::session::clear();
}

#[tokio::test]
async fn non_headless_worker_request_cannot_bypass_tampered_or_paused_rules() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-nonheadless-rules");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    let mut req = unsigned(&env, "7602", "x402", "0.3");
    req.headless_auto_only = false;
    let req = sign(req, &env.worker, WORKER_AGENT_ID);
    trust_seller(&req);
    crate::session::unlock_for_test().unwrap();

    // 1. 기준점 없이 외부 주입된 규칙 파일: 사전 거절과 일반 자율 승인 모두 즉시 차단한다.
    std::fs::write(
        env.dir.0.join("worker_rules.json"),
        br#"{"v":1,"paused":false,"rules":[]}"#,
    )
    .unwrap();
    post(&env, &req);
    assert!(
        super::precheck::refusal_for_tagged(&req).is_some(),
        "변조 규칙은 승인 창 전에 거절되어야 한다"
    );
    let err = crate::session::auto_approve_payment(req.id.clone())
        .await
        .err()
        .expect("변조 규칙은 자율 승인 차단");
    assert_ne!(err, crate::session::NEEDS_PASSWORD);
    assert!(read_attempt_at(&env.dir.0, "7602").unwrap().is_none());

    // 2. 정상 고정된 규칙이 일시정지 상태면 사전 거절은 하지 않되 일반 자율 승인은 비밀번호로 넘긴다.
    std::fs::remove_file(env.dir.0.join("worker_rules.json")).unwrap();
    crate::worker::commands::save_rule_for_test_paused();
    assert!(super::precheck::refusal_for_tagged(&req).is_none());
    let err = crate::session::auto_approve_payment(req.id.clone())
        .await
        .err()
        .expect("일시정지 규칙은 비밀번호 승인 필요");
    assert_eq!(err, crate::session::NEEDS_PASSWORD);
    crate::session::clear();
}

#[tokio::test]
async fn repeat_block_is_told_apart_from_other_blocks() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let env = setup("headless-repeat");
    let _rpc = crate::simulate::tests::payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    mandate("0.5");
    let first = worker_req(&env, "7951", "x402", "0.3");
    trust_seller(&first);
    crate::session::unlock_for_test().unwrap();
    post(&env, &first);
    assert!(matches!(
        try_headless_auto(first).await,
        HeadlessOutcome::Approved(_)
    ));
    // 같은 결제를 바로 다시 청하면 차단 창이 지난 뒤 시도하라는 사유가 따로 간다.
    let again = worker_req(&env, "7952", "x402", "0.3");
    expect_rejected(&env, again, crate::policy::worker::HEADLESS_REPEAT_PREFIX).await;
    crate::session::clear();
}
