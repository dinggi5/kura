// 결제 승인 IPC 프로토콜·직렬화·시도 기록·감시 스레드·거부/무응답 보호 단위 테스트.

use super::approval::{
    admit_approval, approval_in_flight, dead_window_result, settled_attempt_result, ApprovalGuard,
};
use super::commands::{validate_kind, McpAlive};
use super::delivery::write_attempt;
use super::watchdog::{
    set_aside_if_stale_unreadable, should_clear_request, supported_kinds, watch_tick, Heartbeat,
    TickIn, TickOut, WatchState,
};
use super::*;
use crate::store::write_json;
use crate::x402::X402Authorization;

// 파싱 불가 요청 파일은 만료 유예가 지난 경우에만 `.broken.` 으로 격리한다.
#[test]
fn stale_unreadable_request_is_set_aside() {
    let dir = std::env::temp_dir().join(format!("kura-req-aside-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let slot = PaymentSlot::try_acquire(&dir).unwrap();
    let p = slot.request_path();
    fs::write(&p, "{\"id\":").unwrap();
    set_aside_if_stale_unreadable(&slot);
    assert!(p.exists(), "새것은 아직 쓰는 중일 수 있다");
    let old = std::time::SystemTime::now()
        - std::time::Duration::from_secs(APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 5);
    fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(old)
        .unwrap();
    set_aside_if_stale_unreadable(&slot);
    assert!(!p.exists(), "늙은 반쪽은 치운다");
    let backup = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().contains(".broken."))
        .unwrap();
    assert_eq!(fs::read_to_string(backup.path()).unwrap(), "{\"id\":");
    fs::remove_file(backup.path()).unwrap();
    fs::write(&p, [0xff, 0xfe, b'{']).unwrap();
    fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(old)
        .unwrap();
    set_aside_if_stale_unreadable(&slot);
    assert!(!p.exists(), "깨진 UTF-8 도 치운다");
    drop(slot);
    let _ = fs::remove_dir_all(&dir);
}

fn tick_in(now: u64, front_alive: bool, live: bool) -> TickIn {
    TickIn {
        now,
        front_alive,
        live,
        dismissal: crate::tray::Dismissal::No,
        can_beat: true,
    }
}

// 감시 틱의 하트비트·잠든 프론트 깨우기·3회 실패 후 무응답 판정·고정 해제 타임라인을 검증한다.
#[test]
fn watch_tick_timeline() {
    let mut st = WatchState::default();
    let o = watch_tick(&mut st, tick_in(100, true, true));
    assert_eq!(
        o,
        TickOut {
            beat: Some(true),
            ..Default::default()
        }
    );
    assert_eq!(watch_tick(&mut st, tick_in(101, true, true)).beat, None);
    let o = watch_tick(&mut st, tick_in(103, false, true));
    assert_eq!(
        (o.set_pinned, o.wake, o.resolve_dead),
        (Some(true), true, false)
    );
    let o = watch_tick(&mut st, tick_in(110, false, true));
    assert_eq!((o.set_pinned, o.wake), (Some(true), false));
    assert!(watch_tick(&mut st, tick_in(118, false, true)).wake);
    assert!(watch_tick(&mut st, tick_in(133, false, true)).wake);
    assert_eq!(st.wakes_without_poll, 3);
    // 3회째 깨움 뒤 유예 기간 안에는 아직 무응답으로 판정하지 않는다.
    let o = watch_tick(&mut st, tick_in(140, false, true));
    assert!(!o.resolve_dead);
    let o = watch_tick(&mut st, tick_in(148, false, true));
    assert!(o.resolve_dead);
    assert_eq!(o.beat, Some(false));
    // 폴링이 복구되면 카운터와 고정 소유권이 초기화된다.
    watch_tick(&mut st, tick_in(149, true, true));
    assert_eq!((st.wakes_without_poll, st.last_pinned), (0, None));

    // 요청이 사라지면 고정을 한 번 해제하고 이후에는 다시 건드리지 않는다.
    let mut st = WatchState::default();
    watch_tick(&mut st, tick_in(200, false, true));
    let o = watch_tick(&mut st, tick_in(201, false, false));
    assert_eq!((o.set_pinned, o.wake), (Some(false), false));
    let o = watch_tick(&mut st, tick_in(202, false, false));
    assert_eq!(o.set_pinned, None);
}

// 닫아 둔 요청(Hold)은 깨우지 않고, 만료 임박(Remind) 시 재표시하며, 지갑 미설정 시 하트비트를 생략한다.
#[test]
fn watch_tick_respects_dismissal_and_setup() {
    let mut st = WatchState::default();
    let mut i = tick_in(300, false, true);
    i.dismissal = crate::tray::Dismissal::Hold;
    let o = watch_tick(&mut st, i);
    assert!(!o.wake && !o.remind);
    assert_eq!(st.wakes_without_poll, 0);
    let mut i = tick_in(301, true, true);
    i.dismissal = crate::tray::Dismissal::Remind;
    assert!(watch_tick(&mut st, i).remind);
    let mut i = tick_in(400, true, false);
    i.can_beat = false;
    assert_eq!(watch_tick(&mut st, i).beat, None);
}

// 하트비트가 지원하는 결제 방식(`transfer`, `x402`)만 정확히 공지한다.
#[test]
fn heartbeat_advertises_every_kind_we_handle() {
    let kinds = supported_kinds();
    assert_eq!(kinds, vec!["transfer".to_string(), "x402".to_string()]);
    assert!(!kinds.iter().any(|k| k == "x402-direct"));
    let json = serde_json::to_string(&Heartbeat {
        ts: 1,
        ui_ok: true,
        kinds: supported_kinds(),
        capabilities: vec![crate::policy::CAPABILITY_TAINT_V1.into()],
    })
    .unwrap();
    assert!(json.contains("\"x402\""), "{json}");
    assert!(json.contains(r#""capabilities":["taint-v1"]"#));
    assert!(!json.contains("x402-direct"), "{json}");
}

// --- 임시 지갑 디렉터리 통합 경로 ---

fn rec(id: &str, state: &str, status: &str, tx: &str) -> crate::policy::AttemptRecord {
    crate::policy::AttemptRecord {
        v: 1,
        id: id.into(),
        state: state.into(),
        kind: "transfer".into(),
        chain_id: 8453,
        started: 1,
        updated: 1,
        status: status.into(),
        tx_hash: tx.into(),
        detail: String::new(),
        x402: None,
    }
}

fn request_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("payment_request.json"))
}

fn result_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("payment_result.json"))
}

fn put_request(id: &str) {
    let mut r = req_created(now_secs());
    r.id = id.into();
    write_json(request_path().unwrap(), &r).unwrap();
}

fn written_result() -> Option<PaymentResult> {
    fs::read_to_string(result_path().unwrap())
        .ok()
        .map(|s| serde_json::from_str(&s).unwrap())
}

// 시도 기록 상태별(없음·실패·넘김·전송 중·완료·불명·손상) 덮어쓰기 허용 여부를 검증한다.
#[test]
fn settled_attempt_result_reads_the_record() {
    let _d = crate::store::test_dir::use_temp("settled");
    assert!(
        matches!(settled_attempt_result("11"), Ok(None)),
        "기록 없음"
    );
    for st in [crate::policy::ATTEMPT_FAILED, crate::policy::ATTEMPT_HANDED] {
        write_attempt(&rec("11", st, "", "")).unwrap();
        assert!(
            matches!(settled_attempt_result("11"), Ok(None)),
            "{st} 는 다시 승인·거부해도 된다"
        );
    }
    write_attempt(&rec("11", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
    assert!(matches!(settled_attempt_result("11"), Err(())), "나가는 중");
    write_attempt(&rec("11", crate::policy::ATTEMPT_DONE, "approved", "0xA")).unwrap();
    let r = settled_attempt_result("11").unwrap().expect("끝난 결제");
    assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("approved", "0xA"));
    write_attempt(&rec("11", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xB")).unwrap();
    let r = settled_attempt_result("11")
        .unwrap()
        .expect("나갔을 수 있는 결제");
    assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("unknown", "0xB"));
    let p = crate::policy::attempt_path(&data_dir().unwrap(), "11").unwrap();
    fs::write(&p, "{\"v\":").unwrap();
    assert!(matches!(settled_attempt_result("11"), Err(())), "깨진 기록");
}

// 거부 요청이 이미 처리됐거나 진행 중인 결제를 "rejected" 로 덮어쓰지 않는다.
#[test]
fn reject_never_overwrites_a_settled_payment() {
    let _g = crate::finance::TEST_GATE.blocking_lock();
    let _d = crate::store::test_dir::use_temp("reject");

    put_request("21");
    write_attempt(&rec("21", crate::policy::ATTEMPT_DONE, "approved", "0xA")).unwrap();
    let e = reject_payment("21".into(), None).unwrap_err();
    assert!(
        e.contains("이미 처리") || e.contains("already processed"),
        "{e}"
    );
    let r = written_result().expect("진짜 결과를 다시 전한다");
    assert_eq!(
        (r.id.as_str(), r.status.as_str(), r.tx_hash.as_str()),
        ("21", "approved", "0xA")
    );
    assert!(read_request().is_none(), "결과를 전했으니 요청은 치운다");

    let _ = fs::remove_file(result_path().unwrap());
    put_request("22");
    write_attempt(&rec("22", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
    let e = reject_payment("22".into(), None).unwrap_err();
    assert!(
        e.contains("확인하지 못한") || e.contains("couldn't be confirmed"),
        "{e}"
    );
    assert!(
        written_result().is_none(),
        "나가는 중이면 결과 칸을 안 쓴다"
    );
    assert_eq!(
        read_request().map(|r| r.id).as_deref(),
        Some("22"),
        "요청도 그대로"
    );

    put_request("23");
    reject_payment("23".into(), Some("싫어요".into())).unwrap();
    let r = written_result().expect("거부됨");
    assert_eq!(
        (r.id.as_str(), r.status.as_str(), r.detail.as_str()),
        ("23", "rejected", "싫어요")
    );
    assert!(read_request().is_none());

    put_request("24");
    let _ = fs::remove_file(result_path().unwrap());
    {
        let _a = ApprovalGuard::acquire();
        assert!(reject_payment("24".into(), None).is_err());
    }
    assert!(written_result().is_none());
}

// WebView 무응답 시 미착수 요청만 실패(알림) 처리하고, 완료 건은 재전달하며 전송 중은 건드리지 않는다.
#[test]
fn dead_window_keeps_settled_and_sending_payments() {
    let _d = crate::store::test_dir::use_temp("dead");
    let (r, notify) = dead_window_result("31".into()).expect("기록 없음 → 실패");
    assert_eq!((r.status.as_str(), notify), ("failed", true));
    write_attempt(&rec("32", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xC")).unwrap();
    let (r, notify) = dead_window_result("32".into()).expect("불명 → 그 결과");
    assert_eq!(
        (r.status.as_str(), r.tx_hash.as_str(), notify),
        ("unknown", "0xC", false)
    );
    write_attempt(&rec("33", crate::policy::ATTEMPT_SENDING, "", "")).unwrap();
    assert!(
        dead_window_result("33".into()).is_none(),
        "나가는 중 → 손대지 않는다"
    );
}

// 지원하지 않는 결제 방식은 송금으로 폴백하지 않고 즉시 거절한다.
#[test]
fn unknown_kind_is_rejected() {
    for kind in ["x402-direct", "unknown-future-kind"] {
        let mut req = req_created(now_secs());
        req.kind = kind.into();
        let err = validate_kind(&req).expect_err("알 수 없는 kind 가 통과했다");
        assert!(err.contains(kind), "{err}");
    }
}

fn req_created(created: u64) -> PaymentRequest {
    PaymentRequest {
        id: "1".into(),
        token: "USDC".into(),
        to: "0x0".into(),
        amount: "1".into(),
        memo: String::new(),
        created,
        kind: "transfer".into(),
        resource: String::new(),
        chain_id: 0,
        account: 0,
        from: String::new(),
        agent: None,
        lease: false,
        result_protocol: 0,
        taint: Default::default(),
        project: String::new(),
        agent_sig: None,
        headless_auto_only: false,
    }
}

// 송금 결과 매핑: 성공은 approved, 불명은 요청 소비용 Ok(unknown), 확실한 실패만 Err.
#[test]
fn send_outcomes_map_to_results() {
    use crate::transfer::SendError;
    let ok = result_from_send("1", Ok("0xA".into())).unwrap();
    assert_eq!(
        (ok.status.as_str(), ok.tx_hash.as_str()),
        ("approved", "0xA")
    );
    let unk = result_from_send(
        "1",
        Err(SendError::Unknown {
            hash: "0xB".into(),
            msg: "m".into(),
        }),
    )
    .expect("불명은 Ok(결과)여야 요청이 소비된다");
    assert_eq!(
        (
            unk.status.as_str(),
            unk.tx_hash.as_str(),
            unk.detail.as_str()
        ),
        ("unknown", "0xB", "SUBMISSION_UNKNOWN")
    );
    assert_eq!(
        result_from_send("1", Err(SendError::Failed("no".into())))
            .err()
            .as_deref(),
        Some("no")
    );
}

// ApprovalGuard 의 획득과 중첩 Drop 이 진행 중 카운터를 정확히 복원한다.
#[test]
fn approval_guard_marks_in_flight() {
    let _g = crate::finance::TEST_GATE.blocking_lock();
    assert!(!approval_in_flight());
    {
        let _g = ApprovalGuard::acquire();
        assert!(approval_in_flight());
        {
            let _g2 = ApprovalGuard::acquire();
            assert!(approval_in_flight());
        }
        assert!(approval_in_flight(), "안쪽 하나가 끝나도 바깥은 진행 중");
    }
    assert!(!approval_in_flight());
}

// 진행 중 승인이 있거나 요청이 사라진 경우 중복 진입을 거절한다.
#[test]
fn admit_approval_refuses_overlap() {
    let a = req_created(now_secs());
    let mut b = a.clone();
    b.amount = "2".into();
    assert!(admit_approval(Some(&a), &a, false).is_ok());
    let same = admit_approval(Some(&a), &a, true).unwrap_err();
    assert!(same.contains("처리하는 중") || same.contains("still being processed"));
    assert_eq!(admit_approval(Some(&b), &b, true).unwrap_err(), same);
    for pending in [None, Some(&b)] {
        assert_eq!(
            admit_approval(pending, &a, false).unwrap_err(),
            "REVIEW_CHANGED"
        );
    }
    let expired = req_created(now_secs() - APPROVAL_WINDOW_SECS);
    assert_eq!(
        admit_approval(Some(&expired), &expired, false).unwrap_err(),
        "REVIEW_CHANGED"
    );
}

// 고아 요청 파일 삭제는 만료됐고 진행 중 승인이 없을 때만 수행한다(미래 시각은 삭제 제외).
#[test]
fn clears_only_dead_requests_when_nothing_in_flight() {
    let dead = req_created(now_secs() - (APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 10));
    let alive = req_created(now_secs());
    assert!(
        should_clear_request(Some(&dead), false),
        "죽은 요청은 치운다"
    );
    assert!(
        !should_clear_request(Some(&dead), true),
        "승인 진행 중이면 죽은 요청도 안 건드린다"
    );
    assert!(
        !should_clear_request(Some(&alive), false),
        "살아 있는 요청은 사람이 승인할 것이다"
    );
    assert!(!should_clear_request(None, false), "없으면 치울 것도 없다");
    let future = req_created(now_secs() + STALE_GRACE_SECS + 10);
    assert!(is_stale(&future), "미래 시각은 화면에서 감춘다");
    assert!(
        !should_clear_request(Some(&future), false),
        "미래 시각 요청은 늙은 게 아니라 안 지운다"
    );
}

// 방금 생성된 요청은 만료되지 않는다.
#[test]
fn fresh_request_is_not_stale() {
    assert!(!is_stale(&req_created(now_secs())));
}

// 승인 창(5분) 이내의 요청은 유효하다.
#[test]
fn request_within_window_is_not_stale() {
    assert!(!is_stale(&req_created(
        now_secs() - (APPROVAL_WINDOW_SECS - 10)
    )));
}

// 남은 승인 시간이 5분에서 0초까지 카운트다운된다.
#[test]
fn secs_left_counts_down_from_five_minutes() {
    let r = req_created(1_000);
    assert_eq!(secs_left(&r, 1_000), 300);
    assert_eq!(secs_left(&r, 1_240), 60);
    assert_eq!(secs_left(&r, 1_300), 0);
    assert_eq!(secs_left(&r, 1_350), 0);
    assert_eq!(secs_left(&r, 900), 300);
}

// 승인 창과 유예를 모두 초과한 요청은 만료로 판정한다.
#[test]
fn long_expired_request_is_stale() {
    let old = now_secs() - (APPROVAL_WINDOW_SECS + STALE_GRACE_SECS + 10);
    assert!(is_stale(&req_created(old)));
}

// 유예 범위 내의 경미한 미래 시각(시계 오차)은 유효로 본다.
#[test]
fn slightly_future_created_is_not_stale() {
    assert!(!is_stale(&req_created(now_secs() + STALE_GRACE_SECS / 2)));
}

// 유예를 크게 넘는 미래 시각은 만료로 판정한다.
#[test]
fn far_future_created_is_stale() {
    assert!(is_stale(&req_created(now_secs() + 10_000)));
}

// kura-mcp 가 기록한 `agent` 필드 JSON 계약을 역직렬화해 검증한다.
#[test]
fn request_carries_agent_trust_from_mcp() {
    let json = r#"{"id":"1","token":"USDC","to":"0xB0b","amount":"0.01","memo":"",
      "created":1,"kind":"x402","resource":"https://api.example.com/x","chain_id":8453,
      "agent":{"agent_id":123,"chain_id":8453,"registered":true,
      "wallet":"0xB0b","wallet_check":"match","uri_domain":"api.example.com",
      "resource_domain":"api.example.com","domain_check":"match","feedback_clients":20}}"#;
    let r: PaymentRequest = serde_json::from_str(json).unwrap();
    let a = r.agent.expect("agent 필드");
    assert_eq!(a.agent_id, 123);
    assert!(a.registered);
    assert_eq!(a.wallet_check, "match");
    assert_eq!(a.domain_check, "match");
    assert_eq!(a.uri_domain, "api.example.com");
    assert_eq!(a.feedback_clients, Some(20));
}

// `agent` 필드가 없는 요청은 None 으로 역직렬화된다.
#[test]
fn request_without_agent_is_none() {
    let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
    let r: PaymentRequest = serde_json::from_str(json).unwrap();
    assert!(r.agent.is_none());
}

fn trust(registered: bool, wallet: &str, domain: &str) -> AgentTrust {
    AgentTrust {
        agent_id: 1,
        chain_id: 8453,
        registered,
        wallet: "0xB0b".into(),
        wallet_check: wallet.into(),
        uri_domain: "api.example.com".into(),
        resource_domain: "api.example.com".into(),
        domain_check: domain.into(),
        feedback_clients: None,
    }
}

// 자율 승인 차단 조건: 온체인 모순이 확인된 경우에만 true 를 반환한다.
#[test]
fn agent_contradiction_blocks_only_when_contradicted() {
    assert!(!agent_contradicts(None));
    assert!(!agent_contradicts(Some(&trust(true, "match", "match"))));
    assert!(!agent_contradicts(Some(&trust(true, "unset", "unknown"))));
    assert!(!agent_contradicts(Some(&trust(true, "unknown", "unknown"))));
    assert!(agent_contradicts(Some(&trust(true, "differs", "match"))));
    assert!(agent_contradicts(Some(&trust(true, "match", "differs"))));
    assert!(agent_contradicts(Some(&trust(false, "unknown", "unknown"))));
}

// 결제 요청 JSON 직렬화·역직렬화 왕복을 검증한다.
#[test]
fn payment_request_roundtrip() {
    let r = PaymentRequest {
        id: "1780623842000000000".into(),
        token: "USDC".into(),
        to: "0xabc".into(),
        amount: "1.5".into(),
        memo: "데이터 API 1회 호출".into(),
        created: 1780623842,
        kind: "transfer".into(),
        resource: String::new(),
        chain_id: 84_532,
        account: 2,
        from: "0xF39f".into(),
        agent: None,
        lease: false,
        result_protocol: 0,
        taint: Default::default(),
        project: String::new(),
        agent_sig: None,
        headless_auto_only: false,
    };
    let json = serde_json::to_string(&r).unwrap();
    let back: PaymentRequest = serde_json::from_str(&json).unwrap();
    assert_eq!(back.id, "1780623842000000000");
    assert_eq!((back.account, back.from.as_str()), (2, "0xF39f"));
    assert_eq!(back.token, "USDC");
    assert_eq!(back.memo, "데이터 API 1회 호출");
    assert_eq!(back.created, 1780623842);
    assert_eq!(back.kind, "transfer");
}

// 선택 필드가 없는 구버전 요청 파일이 하위 호환 기본값으로 로드된다.
#[test]
fn legacy_payment_request_defaults() {
    let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
    let r: PaymentRequest = serde_json::from_str(json).unwrap();
    assert_eq!(r.kind, "transfer");
    assert!(r.resource.is_empty());
    assert_eq!(r.result_protocol, 0);
    assert_eq!(r.chain_id, 0);
    assert!(r.from.is_empty());
    assert_eq!(r.account, 0);
}

// 각인된 요청은 해당 계정을, 미각인 요청은 고정 계정과 무관하게 0 을 반환한다.
#[tokio::test]
async fn request_account_index_stamp_or_zero() {
    let mut r = req_created(1);
    r.account = 3;
    r.from = "0xabc".into();
    assert_eq!(request_account_index(&r), 3);
    let legacy = req_created(1);
    assert_eq!(request_account_index(&legacy), 0);
    let got = crate::wallet::with_pinned_account(7, async { request_account_index(&legacy) }).await;
    assert_eq!(got, 0);
}

// transfer 결제 결과 JSON 왕복 시 x402 필드가 생략된다.
#[test]
fn payment_result_roundtrip() {
    let r = PaymentResult {
        id: "1".into(),
        status: "approved".into(),
        tx_hash: "0xdeadbeef".into(),
        detail: String::new(),
        x402: None,
    };
    let json = serde_json::to_string(&r).unwrap();
    let back: PaymentResult = serde_json::from_str(&json).unwrap();
    assert_eq!(back.status, "approved");
    assert_eq!(back.tx_hash, "0xdeadbeef");
    assert!(back.detail.is_empty());
    assert!(!json.contains("x402"));
}

// x402 결제 결과 JSON 왕복 시 서명 페이로드가 보존된다.
#[test]
fn x402_payment_result_roundtrip() {
    let r = PaymentResult {
        id: "1".into(),
        status: "approved".into(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: Some(X402Payment {
            signature: "0xsig".into(),
            authorization: X402Authorization {
                from: "0xa".into(),
                to: "0xb".into(),
                value: "10000".into(),
                valid_after: "0".into(),
                valid_before: "99".into(),
                nonce: "0x1".into(),
            },
        }),
    };
    let json = serde_json::to_string(&r).unwrap();
    assert!(json.contains("\"x402\""));
    let back: PaymentResult = serde_json::from_str(&json).unwrap();
    let p = back.x402.expect("x402 페이로드");
    assert_eq!(p.signature, "0xsig");
    assert_eq!(p.authorization.value, "10000");
}

// MCP 하트비트 JSON 파싱 시 client 필드 유무 모두 처리된다.
#[test]
fn mcp_alive_parses() {
    let a: McpAlive = serde_json::from_str(r#"{"ts":1780775675,"client":"claude-code"}"#).unwrap();
    assert_eq!(a.ts, 1780775675);
    assert_eq!(a.client, "claude-code");
    let b: McpAlive = serde_json::from_str(r#"{"ts":1}"#).unwrap();
    assert!(b.client.is_empty());
}

// 거부·감시 실패 종결 기록이 남겨지면 요청 파일이 남아 있어도 재승인이 차단되고 MCP 타임아웃이 종결 결과를 본다.
#[test]
fn terminal_attempt_blocks_retry_after_reject_or_dead_window() {
    use super::delivery::record_terminal_attempt_in;
    let dir = std::env::temp_dir().join(format!("kura-ipc-term-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut req = req_created(100);
    req.id = "reject01".into();
    let res = PaymentResult {
        id: req.id.clone(),
        status: "rejected".into(),
        tx_hash: String::new(),
        detail: "사용자가 거부함".into(),
        x402: None,
    };
    record_terminal_attempt_in(&dir, &req, &res).unwrap();
    let rec = crate::policy::read_attempt_at(&dir, &req.id)
        .unwrap()
        .expect("종결 시도 기록");
    assert_eq!(rec.state, crate::policy::ATTEMPT_DONE);
    assert_eq!(rec.status, "rejected");
    assert!(!crate::policy::attempt_allows_retry(Some(&rec)));
    assert_eq!(
        crate::policy::after_timeout(Some(&rec)),
        crate::policy::AfterTimeout::Finished
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn terminal_delivery_respects_protocol_and_preserves_a_new_slot() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    let _serial = TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("protocol");
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualApproval).unwrap();
    for (id, protocol) in [("A", 0), ("B", 2), ("C", 2)] {
        let mut req = req_created(now_secs());
        req.id = id.into();
        req.result_protocol = protocol;
        write_json(request_path().unwrap(), &req).unwrap();
        let _guard = begin_approval(&permit, &req).unwrap();
        let tx = format!("0x{id}");
        if id == "C" {
            put_request("D");
        }
        finish_approval(&permit, &req, result_from_send(id, Ok(tx.clone()))).unwrap();
        let saved = crate::policy::read_attempt_at(&dir.0, id).unwrap().unwrap();
        assert_eq!(
            (saved.state.as_str(), saved.status.as_str()),
            ("done", "approved")
        );
        assert_eq!(saved.tx_hash, tx);
        assert_eq!(written_result().unwrap().id, "A");
        assert_eq!(
            read_request().map(|r| r.id),
            (id == "C").then(|| "D".into())
        );
    }
    let mut old = req_created(now_secs());
    old.id = "A".into();
    let res = result_from_send("A", Ok("late".into())).unwrap();
    let _lock = super::approval::APPROVAL_ARBITER.lock().unwrap();
    super::delivery::resolve_request(&old, &res).unwrap();
    assert_eq!(read_request().unwrap().id, "D");
    assert_eq!(written_result().unwrap().tx_hash, "0xA");
}

#[test]
fn executed_payment_survives_storage_errors_without_becoming_retryable() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    use crate::store::fault::{self, Fail};
    let _serial = TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("fallback");
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualApproval).unwrap();
    for (id, fault) in [
        ("A", Fail::NotWritten),
        ("B", Fail::NotDurable),
        ("C", Fail::NotWritten),
    ] {
        let mut req = req_created(now_secs());
        req.id = id.into();
        req.result_protocol = 2;
        write_json(request_path().unwrap(), &req).unwrap();
        let guard = begin_approval(&permit, &req).unwrap();
        let fallback = crate::policy::result_file_path(&dir.0, id).unwrap();
        if id == "C" {
            fs::create_dir(&fallback).unwrap();
        }
        fault::next(fault);
        let r = finish_approval(&permit, &req, result_from_send(id, Ok("0xabc".into()))).unwrap();
        drop(guard);
        assert_eq!(r.status, "approved");
        let prior = crate::policy::read_attempt_at(&dir.0, id).unwrap();
        assert!(!crate::policy::attempt_allows_retry(prior.as_ref()));
        if fault == Fail::NotWritten {
            assert_eq!(prior.unwrap().state, "sending");
        }
        if id != "C" {
            let saved: PaymentResult =
                serde_json::from_slice(&fs::read(fallback).unwrap()).unwrap();
            assert_eq!(
                (
                    saved.id.as_str(),
                    saved.status.as_str(),
                    saved.tx_hash.as_str()
                ),
                (id, "approved", "0xabc")
            );
        }
        assert!(!result_path().unwrap().exists());
        assert!(read_request().is_none());
        write_json(request_path().unwrap(), &req).unwrap();
        assert!(begin_approval(&permit, &req).is_err());
    }
}

#[test]
fn pruning_preserves_active_and_recent_attempts_and_results() {
    use crate::policy;
    let dir = crate::store::test_dir::use_temp("prune");
    put_request("active");
    let old = std::time::SystemTime::now()
        - std::time::Duration::from_secs(policy::APPROVAL_KEEP_SECS + 5);
    for sub in ["approvals", "results"] {
        for id in ["active", "recent", "stale"] {
            let p = dir.0.join(sub).join(format!("{id}.json"));
            write_json(p.clone(), &rec(id, "done", "approved", "hash")).unwrap();
            if id != "recent" {
                fs::File::options()
                    .write(true)
                    .open(p)
                    .unwrap()
                    .set_modified(old)
                    .unwrap();
            }
        }
    }
    super::delivery::prune_attempts();
    for sub in ["approvals", "results"] {
        let root = dir.0.join(sub);
        assert!(root.join("active.json").exists());
        assert!(root.join("recent.json").exists());
        assert!(!root.join("stale.json").exists());
    }
}

#[test]
fn expired_lease_blocks_approval_and_rejection_before_recording() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    let _serial = TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("lease");
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualApproval).unwrap();
    let mut req = req_created(now_secs());
    req.lease = true;
    let path = request_path().unwrap();
    write_json(path.clone(), &req).unwrap();
    let old = std::time::SystemTime::now()
        - std::time::Duration::from_secs(crate::policy::REQUEST_LEASE_SECS + 5);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(begin_approval(&permit, &req).is_err());
    assert!(reject_payment(req.id.clone(), None).is_err());
    assert!(crate::policy::read_attempt_at(&dir.0, &req.id)
        .unwrap()
        .is_none());
    assert!(path.exists());
}

#[test]
fn lockless_withdrawal_during_sending_restores_previous_attempt() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    let _serial = TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("withdraw-during-sending");
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualApproval).unwrap();
    for (id, previous) in [
        ("11", None),
        (
            "12",
            Some(rec("12", crate::policy::ATTEMPT_FAILED, "failed", "")),
        ),
        ("13", Some(rec("13", crate::policy::ATTEMPT_HANDED, "", ""))),
        ("14", None),
        ("15", None),
    ] {
        let mut req = req_created(now_secs());
        req.id = id.into();
        req.lease = true;
        let path = request_path().unwrap();
        write_json(path.clone(), &req).unwrap();
        if let Some(record) = &previous {
            write_attempt(record).unwrap();
        }
        let mut wrote = false;
        let result = approval::begin_approval_with(&permit, &req, |record| {
            assert!(PaymentSlot::try_acquire(&dir.0).is_err());
            assert_eq!(record.state, crate::policy::ATTEMPT_SENDING);
            match id {
                "13" => put_request("99"),
                "15" => {
                    let mut changed = req.clone();
                    changed.amount = "2".into();
                    write_json(path.clone(), &changed).unwrap();
                }
                "14" => fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(
                        std::time::SystemTime::now()
                            - std::time::Duration::from_secs(crate::policy::REQUEST_LEASE_SECS + 5),
                    )
                    .unwrap(),
                _ => fs::remove_file(&path).unwrap(),
            }
            write_attempt(record)?;
            wrote = true;
            Ok(())
        });
        assert!(wrote && result.is_err());
        assert!(!approval_in_flight());
        assert_eq!(
            crate::policy::read_attempt_at(&dir.0, id).unwrap(),
            previous
        );
        if id == "13" {
            assert_eq!(read_request().unwrap().id, "99");
        }
    }
}

#[test]
fn review_digest_includes_displayed_agent_identity() {
    let mut req = req_created(now_secs());
    let unsigned = review::request_digest(&req);
    req.agent = Some(trust(true, "match", "match"));
    let checked = review::request_digest(&req);
    assert_ne!(checked, unsigned);
    req.agent.as_mut().unwrap().feedback_clients = Some(12);
    assert_ne!(review::request_digest(&req), checked);
}

#[tokio::test]
async fn approve_with_budget_rejects_simultaneous_project_budget_and_trust() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("approve-project-trust-conflict");
    crate::wallet::fixture_wallet();
    let chain_id = crate::settings::read_settings().chain_id;
    let mut req = req_created(now_secs());
    req.id = "conflict-1".into();
    req.kind = crate::policy::KIND_X402.into();
    req.token = "USDC".into();
    req.resource = "https://api.example/v1".into();
    req.chain_id = chain_id;
    write_json(request_path().unwrap(), &req).unwrap();

    let err = commands::approve_with_budget(
        req.id.clone(),
        "pw".into(),
        (None, None, None, None),
        Some("1".into()),
        true,
    )
    .await
    .err()
    .expect("project_budget + trust must fail");
    assert!(
        err.contains("프로젝트 예산") || err.contains("project budget"),
        "unexpected error: {err}"
    );
    assert!(live_request().is_some_and(|r| r.id == "conflict-1"));
    assert!(crate::policy::read_attempt_at(&dir.0, "conflict-1")
        .unwrap()
        .is_none());
}

#[test]
fn precheck_refuse_outside_records_agent_mandate_and_origin() {
    use crate::agents::ensure_key;
    use crate::policy::{request_message, AgentSig};
    use alloy::signers::SignerSync;

    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("precheck-blocked-tag");
    let w = crate::wallet::fixture_wallet();
    let chain_id = crate::settings::read_settings().chain_id;

    ensure_key("claude-code", Some("pw".into())).unwrap();
    let mandate = crate::agents::view::set_mandate(
        "claude-code".into(),
        Some("pw".into()),
        "1".into(),
        "1".into(),
        vec!["https://allowed.example".into()],
        0,
        false,
        None,
    )
    .unwrap();
    let key_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.0.join("agents/claude-code.key")).unwrap(),
    )
    .unwrap();
    let signer: alloy::signers::local::PrivateKeySigner =
        key_json["secret"].as_str().unwrap().parse().unwrap();
    let agent_addr = alloy::primitives::hex::encode_prefixed(signer.address().as_slice());

    let mut req = req_created(now_secs());
    req.id = "precheckoutside1".into();
    req.kind = crate::policy::KIND_X402.into();
    req.token = "USDC".into();
    req.amount = "2".into();
    req.resource = "https://allowed.example/api?q=1".into();
    req.chain_id = chain_id;
    req.from = w.address.clone();
    req.project = "audit-proj".into();
    let sig = signer
        .sign_message_sync(&request_message(&crate::agents::fields(&req)))
        .unwrap();
    req.agent_sig = Some(AgentSig {
        id: "claude-code".into(),
        address: agent_addr,
        sig: alloy::primitives::hex::encode_prefixed(sig.as_bytes()),
    });
    write_json(request_path().unwrap(), &req).unwrap();

    super::precheck::refuse_outside();

    assert!(live_request().is_none());
    let rows = crate::history::get_history(None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "blocked");
    assert_eq!(rows[0].agent, "claude-code");
    assert_eq!(rows[0].project, "audit-proj");
    assert_eq!(rows[0].mandate, mandate.id);
    assert_eq!(rows[0].origin, "https://allowed.example");
}
