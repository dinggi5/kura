// 결제 IPC 요청·하트비트·single-flight·임대 갱신·타임아웃 경합 단위 테스트.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::erc8004::AgentTrust;

use super::heartbeat::{bundle_of, is_fresh, Heartbeat};
use super::request::{claim_request_file, write_request_kind};
use super::wait::{
    await_result_in, await_result_with, cancel_request_at, touch_if_mine, CancelOnDrop,
};
use super::*;

/// `.app/Contents/MacOS/` 내부 바이너리만 앱 번들 경로를 반환한다.
#[test]
fn bundle_of_only_inside_an_app_bundle() {
    assert_eq!(
        bundle_of(Path::new("/Applications/Kura.app/Contents/MacOS/kura-mcp")),
        Some(PathBuf::from("/Applications/Kura.app"))
    );
    assert_eq!(
        bundle_of(Path::new(
            "/Users/a/Applications/Kura 2.app/Contents/MacOS/kura-mcp"
        )),
        Some(PathBuf::from("/Users/a/Applications/Kura 2.app"))
    );
    assert_eq!(
        bundle_of(Path::new("/Users/a/src/kura/target/debug/kura-mcp")),
        None
    );
    assert_eq!(
        bundle_of(Path::new("/Applications/Kura/Contents/MacOS/kura-mcp")),
        None
    );
    assert_eq!(
        bundle_of(Path::new(
            "/Applications/Kura.app/Contents/Resources/kura-mcp"
        )),
        None
    );
    assert_eq!(bundle_of(Path::new("/kura-mcp")), None);
}

/// 고정 체인(`pin`)과 활성 체인이 다르면 요청 파일을 쓰기 전에 거절한다.
#[test]
fn x402_request_refuses_when_chain_moved() {
    let err = write_request_kind(
        "USDC",
        "0xabc",
        "0.01",
        "",
        crate::policy::KIND_X402,
        "",
        None,
        Some(0),
        &[],
        super::X402RequestMeta::default(),
    )
    .expect_err("체인이 다르면 거절");
    assert!(err.contains("네트워크") || err.contains("network"), "{err}");
}

/// `PaymentRequest` JSON 왕복 직렬화를 검증한다.
#[test]
fn payment_request_roundtrip() {
    let r = PaymentRequest {
        id: "123".into(),
        token: "USDC".into(),
        to: "0xabc".into(),
        amount: "1.5".into(),
        memo: "데이터 API 호출".into(),
        created: 100,
        kind: "transfer".into(),
        resource: String::new(),
        chain_id: 84_532,
        account: 1,
        from: "0xOne".into(),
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
    assert_eq!(back.id, "123");
    assert_eq!((back.account, back.from.as_str()), (1, "0xOne"));
    assert_eq!(back.token, "USDC");
    assert_eq!(back.memo, "데이터 API 호출");
    assert_eq!(back.kind, "transfer");
}

/// `ui_ok`가 없는 구버전 하트비트는 기본값 `true`로 역직렬화된다.
#[test]
fn heartbeat_without_ui_ok_is_alive() {
    let h: Heartbeat = serde_json::from_str(r#"{"ts":100}"#).unwrap();
    assert!(h.ui_ok, "옛 하트비트는 「띄울 수 있다」로 읽혀야 한다");
    let h: Heartbeat = serde_json::from_str(r#"{"ts":100,"ui_ok":false}"#).unwrap();
    assert!(!h.ui_ok);
    assert!(!h.supports(kura_shared::CAPABILITY_TAINT_V1));
    let current: Heartbeat =
        serde_json::from_str(r#"{"ts":100,"capabilities":["other","taint-v1"]}"#).unwrap();
    assert!(current.supports(kura_shared::CAPABILITY_TAINT_V1));
}

/// `kind`/`resource`가 없는 구버전 요청 파일의 기본값을 검증한다.
#[test]
fn legacy_request_defaults_to_transfer() {
    let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
    let r: PaymentRequest = serde_json::from_str(json).unwrap();
    assert_eq!(r.kind, "transfer");
    assert_eq!(r.resource, "");
    assert_eq!(r.result_protocol, 0);
    assert!(!r.taint.is_clear());
    assert!(r.agent.is_none());
}

/// `agent`가 `None`이면 직렬화된 JSON에서 키를 생략한다.
#[test]
fn agent_field_is_omitted_when_absent() {
    let r = PaymentRequest {
        id: "1".into(),
        token: "USDC".into(),
        to: "0xabc".into(),
        amount: "1".into(),
        memo: String::new(),
        created: 1,
        kind: "x402".into(),
        resource: "https://api.example.com/x".into(),
        chain_id: 8453,
        account: 0,
        from: String::new(),
        agent: None,
        lease: false,
        result_protocol: 0,
        taint: Default::default(),
        project: String::new(),
        agent_sig: None,
        headless_auto_only: false,
    };
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains("agent"), "{json}");
}

/// `x402` 필드가 없는 구버전 `PaymentResult` 역직렬화를 검증한다.
#[test]
fn payment_result_parses() {
    let json = r#"{"id":"1","status":"approved","tx_hash":"0xhash","detail":""}"#;
    let r: PaymentResult = serde_json::from_str(json).unwrap();
    assert_eq!(r.status, "approved");
    assert_eq!(r.tx_hash, "0xhash");
    assert!(r.x402.is_none());
}

/// x402 `PaymentResult`가 서명 페이로드를 역직렬화하는지 검증한다.
#[test]
fn x402_result_carries_payment() {
    let json = r#"{"id":"1","status":"approved","tx_hash":"","detail":"",
      "x402":{"signature":"0xsig","authorization":{"from":"0xa","to":"0xb",
      "value":"10000","validAfter":"0","validBefore":"99","nonce":"0x1"}}}"#;
    let r: PaymentResult = serde_json::from_str(json).unwrap();
    let p = r.x402.expect("x402 페이로드");
    assert_eq!(p.signature, "0xsig");
    assert_eq!(p.authorization.value, "10000");
}

/// 활성 체인과 `chain_id`가 다른 에이전트 대조 결과는 필터링된다.
#[test]
fn agent_from_another_chain_is_dropped() {
    let here = crate::chain::active_chain().chain_id;
    let mk = |chain_id: u64| AgentTrust {
        agent_id: 1,
        chain_id,
        registered: true,
        wallet: "0xB0b".into(),
        wallet_check: "match".into(),
        uri_domain: "api.example.com".into(),
        resource_domain: "api.example.com".into(),
        domain_check: "match".into(),
        feedback_clients: None,
    };
    assert!(Some(mk(here)).filter(|a| a.chain_id == here).is_some());
    assert!(Some(mk(here + 1)).filter(|a| a.chain_id == here).is_none());
}

/// 하트비트 신선도 경계(10초 및 시계 역전)를 검증한다.
#[test]
fn heartbeat_freshness() {
    assert!(is_fresh(1000, 1000));
    assert!(is_fresh(1010, 1000));
    assert!(!is_fresh(1011, 1000));
    assert!(is_fresh(1000, 2000));
}

#[test]
fn new_id_is_128_bit_lowercase_hex() {
    let id = new_id();
    assert_eq!(id.len(), 32);
    assert!(id
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    assert_ne!(id, new_id());
}

/// `claim_request_file`의 single-flight 보장과 임시 파일 미잔류를 검증한다.
#[test]
fn claim_request_is_single_flight() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-claim-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("payment_request.json");
    let _ = fs::remove_file(&path);

    assert!(claim_request_file(&dir, "first", b"first").is_ok());
    assert!(claim_request_file(&dir, "second", b"second").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "first");

    let _ = fs::remove_file(&path);
    assert!(claim_request_file(&dir, "third", b"third").is_ok());
    assert!(claim_request_file(&dir, "fourth", b"fourth").is_err());
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"payment_request.lock".into()));
    let _ = fs::remove_dir_all(&dir);
}

fn write_req(path: &Path, id: &str) {
    write_req_kind(path, id, "transfer");
}

fn write_req_kind(path: &Path, id: &str, kind: &str) {
    let r = PaymentRequest {
        id: id.into(),
        token: "USDC".into(),
        to: "0x0".into(),
        amount: "1".into(),
        memo: String::new(),
        created: 0,
        kind: kind.into(),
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
    };
    fs::write(path, serde_json::to_string(&r).unwrap()).unwrap();
}

/// `cancel_request_at`은 `id`가 일치하는 요청 파일만 삭제한다.
#[test]
fn cancel_only_removes_my_request() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-cancel-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("payment_request.json");

    write_req(&path, "A");
    assert_eq!(
        cancel_request_at(&path, "B"),
        crate::policy::RemoveOutcome::OtherRequest
    );
    assert!(path.exists(), "다른 id 의 요청은 남아야 한다");
    assert_eq!(
        cancel_request_at(&path, "A"),
        crate::policy::RemoveOutcome::Removed
    );
    assert!(!path.exists(), "내 요청은 거둬야 한다");

    assert_eq!(
        cancel_request_at(&path, "A"),
        crate::policy::RemoveOutcome::Absent
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `CancelOnDrop`은 대기 중 drop 시 요청을 삭제하고 정상 반환 시에는 유지한다.
#[test]
fn drop_while_waiting_cancels_but_normal_return_does_not() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-drop-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("payment_request.json");

    write_req(&path, "A");
    {
        let _g = CancelOnDrop {
            id: "A",
            path: &path,
            armed: true,
        };
    }
    assert!(!path.exists(), "대기 중 버려지면 요청을 거둔다");

    write_req(&path, "A");
    {
        let mut g = CancelOnDrop {
            id: "A",
            path: &path,
            armed: true,
        };
        g.armed = false;
    }
    assert!(path.exists(), "정상 반환이면 거두지 않는다");
    let _ = fs::remove_dir_all(&dir);
}

// --- 시간 초과 처리 ---

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kura-mcp-late-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// 테스트용 결제 시도 기록을 작성한다.
fn write_attempt(dir: &Path, id: &str, state: &str, status: &str, tx: &str) {
    let rec = crate::policy::AttemptRecord {
        v: 1,
        id: id.into(),
        state: state.into(),
        kind: "transfer".into(),
        chain_id: 84_532,
        started: 1,
        updated: 1,
        status: status.into(),
        tx_hash: tx.into(),
        detail: String::new(),
        x402: None,
    };
    let path = crate::policy::attempt_path(dir, id).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string(&rec).unwrap()).unwrap();
}

/// 승인이 시작되지 않은 타임아웃은 요청을 회수하고 `None`을 반환한다.
#[tokio::test]
async fn timeout_with_nothing_started_is_none_and_withdraws() {
    let dir = tmp_dir("none");
    let req = dir.join("payment_request.json");
    write_req(&req, "A");
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5)).await;
    assert!(r.is_none());
    assert!(!req.exists(), "시간 초과면 요청을 거둔다");
    let _ = fs::remove_dir_all(&dir);
}

/// 미전송 확정 실패(`ATTEMPT_FAILED`) 기록은 타임아웃 시 `None`을 반환한다.
#[tokio::test]
async fn failed_record_means_nothing_left() {
    let dir = tmp_dir("failed");
    write_req(&dir.join("payment_request.json"), "A");
    write_attempt(&dir, "A", crate::policy::ATTEMPT_FAILED, "failed", "");
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5)).await;
    assert!(r.is_none());
    let _ = fs::remove_dir_all(&dir);
}

/// 타임아웃 시점에 GUI가 전송 중(`sending`)이면 완료를 기다려 시도 기록의 결과를 반환한다.
#[tokio::test]
async fn timeout_while_gui_is_sending_returns_its_outcome() {
    let dir = tmp_dir("sending");
    let req = dir.join("payment_request.json");
    write_req(&req, "A");
    write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
    let d2 = dir.clone();
    let gui = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        write_attempt(&d2, "A", crate::policy::ATTEMPT_DONE, "approved", "0xT");
    });
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(10))
        .await
        .expect("전송 중이던 승인은 None(응답 없음)이 아니다");
    assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("approved", "0xT"));
    assert!(
        !req.exists(),
        "요청은 먼저 거둔다 — 새 승인이 시작되지 않게"
    );
    gui.await.unwrap();
    let _ = fs::remove_dir_all(&dir);
}

/// 추가 대기(`late_wait`)까지 초과해도 `sending`이면 `status = "unknown"`을 반환한다.
#[tokio::test]
async fn still_sending_after_the_late_wait_is_unknown() {
    let dir = tmp_dir("stuck");
    write_req(&dir.join("payment_request.json"), "A");
    write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_millis(800))
        .await
        .expect("불명은 None 이 아니다");
    assert_eq!(r.status, "unknown");
    assert!(!r.detail.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

/// 타임아웃 후 시도 기록이 손상되어 있으면 `None`이 아니라 `status = "unknown"`을 반환한다.
#[tokio::test]
async fn broken_attempt_after_timeout_is_unknown() {
    let dir = tmp_dir("broken-attempt");
    write_req(&dir.join("payment_request.json"), "A");
    write_attempt(&dir, "A", crate::policy::ATTEMPT_SENDING, "", "");
    fs::write(crate::policy::attempt_path(&dir, "A").unwrap(), "{\"v\":1,").unwrap();
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_millis(800))
        .await
        .expect("못 읽는 기록은 「안 나감」(None)이 아니다");
    assert_eq!(r.status, "unknown");
    let _ = fs::remove_dir_all(&dir);
}

/// `ATTEMPT_UNKNOWN` 시도 기록의 `tx_hash`가 그대로 전달되는지 검증한다.
#[tokio::test]
async fn unknown_record_carries_its_tx() {
    let dir = tmp_dir("unknown");
    write_req(&dir.join("payment_request.json"), "A");
    write_attempt(&dir, "A", crate::policy::ATTEMPT_UNKNOWN, "unknown", "0xU");
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("unknown", "0xU"));
    let _ = fs::remove_dir_all(&dir);
}

/// 타임아웃 직전 도착한 내 `id`의 결과 파일은 수거하고 타 `id` 결과는 무시한다.
#[tokio::test]
async fn result_that_raced_the_timeout_is_kept() {
    let dir = tmp_dir("raced");
    write_req(&dir.join("payment_request.json"), "A");
    let res = dir.join("payment_result.json");
    fs::write(
        &res,
        r#"{"id":"B","status":"approved","tx_hash":"0xB","detail":""}"#,
    )
    .unwrap();
    assert!(
        await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(1))
            .await
            .is_none(),
        "남의 결과는 내 것이 아니다"
    );
    assert!(res.exists(), "남의 결과 파일은 건드리지 않는다");
    fs::write(
        &res,
        r#"{"id":"A","status":"approved","tx_hash":"0xA","detail":""}"#,
    )
    .unwrap();
    let r = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(r.tx_hash, "0xA");
    let _ = fs::remove_dir_all(&dir);
}

/// `touch_if_mine`은 내 `id`의 기존 요청 파일 mtime만 갱신한다.
#[test]
fn touch_only_refreshes_my_existing_request() {
    let dir = tmp_dir("touch");
    let path = dir.join("payment_request.json");
    touch_if_mine(&path, "A");
    assert!(!path.exists(), "없는 요청을 되살리면 안 된다");
    write_req(&path, "A");
    let old = SystemTime::now() - Duration::from_secs(600);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    touch_if_mine(&path, "B");
    let m = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    assert!(
        m(&path) <= old + Duration::from_secs(1),
        "남의 id 로는 안 바뀐다"
    );
    touch_if_mine(&path, "A");
    assert!(m(&path) > old + Duration::from_secs(500));
    let _ = fs::remove_dir_all(&dir);
}

/// 회수가 IoError로 실패하면 시도 기록이 없거나 failed·handed여도 미전송(None)으로 단정하지 않고 unknown을 반환한다.
#[tokio::test]
async fn timeout_cancel_io_error_returns_unknown_not_none() {
    let dir = tmp_dir("cancel-io-err");
    let r = await_result_with(&dir, "A", Duration::ZERO, Duration::from_secs(1), |_, _| {
        crate::policy::RemoveOutcome::IoError
    })
    .await
    .expect("회수 실패 시 None 이 아니라 unknown 을 반환해야 한다");
    assert_eq!(r.status, "unknown");
    assert!(r.tx_hash.is_empty());

    // failed·handed 기록은 요청 파일이 재승인 가능 상태로 남으므로 동일하게 unknown 을 반환한다.
    for state in [crate::policy::ATTEMPT_FAILED, crate::policy::ATTEMPT_HANDED] {
        write_attempt(&dir, "A", state, "", "");
        let r = await_result_with(&dir, "A", Duration::ZERO, Duration::from_secs(1), |_, _| {
            crate::policy::RemoveOutcome::IoError
        })
        .await
        .expect("재승인 가능 상태에서도 회수 실패는 unknown 이어야 한다");
        assert_eq!(r.status, "unknown");
    }

    // 이미 완료된 시도 기록이 있으면 회수 실패와 무관하게 최종 결과를 반환한다.
    write_attempt(&dir, "A", crate::policy::ATTEMPT_DONE, "approved", "0xDone");
    let r = await_result_with(&dir, "A", Duration::ZERO, Duration::from_secs(1), |_, _| {
        crate::policy::RemoveOutcome::IoError
    })
    .await
    .unwrap();
    assert_eq!(
        (r.status.as_str(), r.tx_hash.as_str()),
        ("approved", "0xDone")
    );
    let _ = fs::remove_dir_all(&dir);
}

/// 실제 파일 시스템 권한 오류로 요청 파일을 옮기지 못해도 await_result_in 이 unknown 을 반환한다.
#[cfg(unix)]
#[tokio::test]
async fn timeout_cancel_readonly_dir_returns_unknown() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tmp_dir("cancel-ro");
    let req_path = dir.join("payment_request.json");
    write_req(&req_path, "A");
    let ro = fs::Permissions::from_mode(0o500);
    let rw = fs::Permissions::from_mode(0o700);
    fs::set_permissions(&dir, ro).unwrap();
    let res = await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(1)).await;
    fs::set_permissions(&dir, rw).unwrap();

    let r = res.expect("읽기 전용 디렉터리에서 회수 실패 시 unknown 이어야 한다");
    assert_eq!(r.status, "unknown");
    assert!(
        req_path.exists(),
        "회수 실패한 요청 파일은 그대로 남아 있다"
    );
    let _ = fs::remove_dir_all(&dir);
}

fn signed_result(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id, "status": "approved", "tx_hash": "", "detail": "",
        "x402": {"signature": "0xsig", "authorization": {
            "from": "0xaaa", "to": "0xbbb", "value": "1234567",
            "validAfter": "1", "validBefore": "61", "nonce": format!("0x{}", "ab".repeat(32))
        }}
    })
}

#[tokio::test]
async fn late_signature_wins_over_unconfirmed_cancel_only_for_its_request() {
    use crate::policy::RemoveOutcome;

    let dir = tmp_dir("x402-cancel");
    let req = dir.join("payment_request.json");
    let res = dir.join("payment_result.json");
    write_req_kind(&req, "A", "x402");
    for id in ["B", "A"] {
        let approval = signed_result(id);
        let result = await_result_with(&dir, "A", Duration::ZERO, Duration::ZERO, |_, _| {
            // 첫 폴링과 회수 직후 재확인 사이에 GUI가 결과를 남긴다.
            io::write_atomic(&res, approval.to_string().as_bytes()).unwrap();
            RemoveOutcome::IoError
        })
        .await
        .expect("회수 미확정 상태를 미결제로 처리했다");
        assert_eq!(result.id, "A");
        assert!(req.exists());
        if id == "B" {
            assert_eq!(result.status, "unknown");
            assert!(result.x402.is_none());
            assert_eq!(fs::read_to_string(&res).unwrap(), approval.to_string());
        } else {
            assert_eq!(result.status, "approved");
            assert_eq!(
                serde_json::to_value(result.x402.unwrap()).unwrap(),
                approval["x402"]
            );
            assert!(res.exists());
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn late_signed_attempt_survives_missing_result_and_repeated_recovery() {
    use crate::policy::{self, ATTEMPT_DONE, ATTEMPT_SENDING};

    let dir = tmp_dir("x402-recovery");
    let req = dir.join("payment_request.json");
    write_req_kind(&req, "A", "x402");
    let path = policy::attempt_path(&dir, "A").unwrap();
    let mut record = serde_json::json!({
        "v": 1, "id": "A", "state": ATTEMPT_SENDING, "kind": "x402",
        "chain_id": 84532, "started": 1, "updated": 1
    });
    io::write_atomic(&path, record.to_string().as_bytes()).unwrap();
    let payload = signed_result("A")["x402"].clone();
    // 회수와 첫 시도 기록 조회를 끝낸 뒤에만 승인 완료 기록을 쓴다.
    let (late, ()) = tokio::join!(
        biased;
        await_result_in(&dir, "A", Duration::ZERO, Duration::from_secs(5)),
        async {
            assert!(!req.exists());
            record["state"] = ATTEMPT_DONE.into();
            record["status"] = "approved".into();
            record["x402"] = payload.clone();
            io::write_atomic(&path, record.to_string().as_bytes()).unwrap();
        }
    );
    let recovered = await_result_in(&dir, "A", Duration::ZERO, Duration::ZERO).await;
    for result in [late, recovered] {
        let result = result.expect("서명 완료 기록을 미결제로 처리했다");
        assert_eq!(result.id, "A");
        assert_eq!(result.status, "approved");
        assert_eq!(serde_json::to_value(result.x402.unwrap()).unwrap(), payload);
    }
    let prior = policy::read_attempt_at(&dir, "A").unwrap();
    assert!(!policy::attempt_allows_retry(prior.as_ref()));
    fs::remove_dir_all(dir).unwrap();
}

async fn normal_result(dir: &Path, id: &str) -> PaymentResult {
    tokio::time::timeout(
        Duration::from_secs(2),
        await_result_in(dir, id, APPROVAL_TIMEOUT, LATE_SEND_WAIT),
    )
    .await
    .expect("정상 폴링이 결과를 놓쳤다")
    .expect("결과를 미전송으로 처리했다")
}

#[tokio::test]
async fn delayed_consumer_recovers_each_result_on_normal_poll() {
    let dir = tmp_dir("consecutive");
    let req = dir.join("payment_request.json");
    let legacy = dir.join("payment_result.json");
    fs::write(&legacy, signed_result("older").to_string()).unwrap();
    for id in ["A", "B", "C"] {
        let raw = serde_json::json!({"id":id, "result_protocol":2});
        claim_request_file(&dir, id, raw.to_string().as_bytes()).unwrap();
        write_attempt(&dir, id, "done", "approved", &format!("0x{id}"));
        assert!(cancel_request_at(&req, id).confirmed_gone());
    }
    for id in ["B", "C", "A"] {
        let r = normal_result(&dir, id).await;
        assert_eq!(r.id, id);
        assert_eq!(r.status, "approved");
        assert_eq!(r.tx_hash, format!("0x{id}"));
        assert!(r.detail.is_empty() && r.x402.is_none());
    }
    assert_eq!(
        fs::read_to_string(legacy).unwrap(),
        signed_result("older").to_string()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn normal_poll_cleans_up_after_gui_exit_and_preserves_successor() {
    let dir = tmp_dir("exit");
    let req = dir.join("payment_request.json");
    write_req(&req, "A");
    let (result, ()) = tokio::join!(
        biased;
        normal_result(&dir, "A"),
        async { write_attempt(&dir, "A", "done", "approved", "0xA") }
    );
    assert_eq!(result.tx_hash, "0xA");
    assert!(!req.exists());
    write_req(&req, "B");
    assert_eq!(normal_result(&dir, "A").await.tx_hash, "0xA");
    assert_eq!(
        crate::policy::PaymentSlot::try_acquire(&dir)
            .unwrap()
            .pending_id()
            .unwrap()
            .as_deref(),
        Some("B")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn delivery_distinguishes_terminal_retryable_and_broken_attempts() {
    use super::delivery::{poll_delivery, Delivery};
    let dir = tmp_dir("classify");
    let path = crate::policy::attempt_path(&dir, "A").unwrap();
    for (state, status) in [
        ("done", "approved"),
        ("done", "rejected"),
        ("done", "failed"),
        ("unknown", "unknown"),
    ] {
        write_attempt(&dir, "A", state, status, "hash");
        let Delivery::Ready(r) = poll_delivery(&dir, "A") else {
            panic!("{state}/{status}")
        };
        assert_eq!((r.status.as_str(), r.tx_hash.as_str()), (status, "hash"));
    }
    for state in ["sending", "failed", "handed"] {
        write_attempt(&dir, "A", state, "failed", "");
        assert!(matches!(poll_delivery(&dir, "A"), Delivery::Pending));
    }
    write_attempt(&dir, "A", "done", "approved", "hash");
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (field, value) in [
        ("v", serde_json::json!(2)),
        ("id", "B".into()),
        ("state", "future".into()),
        ("status", "future".into()),
        ("kind", "x402".into()),
        ("x402", serde_json::json!({"signature":42})),
    ] {
        let mut rec = original.clone();
        rec[field] = value;
        fs::write(&path, rec.to_string()).unwrap();
        assert!(
            matches!(poll_delivery(&dir, "A"), Delivery::Indeterminate),
            "{field}"
        );
        let r = await_result_in(&dir, "A", Duration::ZERO, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(r.status, "unknown");
    }
    fs::write(&path, "{").unwrap();
    assert!(matches!(poll_delivery(&dir, "A"), Delivery::Indeterminate));
    let result = await_result_with(&dir, "A", Duration::ZERO, Duration::ZERO, |_, _| {
        fs::remove_file(&path).unwrap();
        crate::policy::RemoveOutcome::Absent
    })
    .await
    .unwrap();
    assert_eq!(result.status, "unknown");
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn fallback_is_consumed_only_for_its_request_in_normal_and_late_wait() {
    use super::delivery::{poll_delivery, Delivery};
    let dir = tmp_dir("fallback");
    let path = crate::policy::result_file_path(&dir, "A").unwrap();
    io::write_atomic(&path, signed_result("B").to_string().as_bytes()).unwrap();
    assert!(matches!(poll_delivery(&dir, "A"), Delivery::Indeterminate));
    assert!(path.exists());
    let signed = signed_result("A");
    io::write_atomic(&path, signed.to_string().as_bytes()).unwrap();
    for id in ["B", "C"] {
        let request = serde_json::json!({"id":id, "result_protocol":2});
        claim_request_file(&dir, id, request.to_string().as_bytes()).unwrap();
        write_attempt(&dir, id, "done", "rejected", "");
        assert_eq!(normal_result(&dir, id).await.status, "rejected");
    }
    let res = normal_result(&dir, "A").await;
    assert_eq!(
        serde_json::to_value(res.x402.unwrap()).unwrap(),
        signed["x402"]
    );
    assert!(!path.exists());
    write_attempt(&dir, "A", "sending", "", "");
    let late = await_result_with(&dir, "A", Duration::ZERO, Duration::ZERO, |_, _| {
        io::write_atomic(&path, signed.to_string().as_bytes()).unwrap();
        crate::policy::RemoveOutcome::Absent
    })
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(late.x402.unwrap()).unwrap(),
        signed["x402"]
    );
    assert!(!path.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn claim_checks_existing_attempt_fallback_and_legacy_result() {
    let dir = tmp_dir("collision");
    for path in [
        crate::policy::attempt_path(&dir, "A").unwrap(),
        crate::policy::result_file_path(&dir, "A").unwrap(),
        dir.join("payment_result.json"),
    ] {
        io::write_atomic(&path, signed_result("A").to_string().as_bytes()).unwrap();
        assert!(claim_request_file(&dir, "A", br#"{"id":"A"}"#).is_err());
        assert!(!dir.join("payment_request.json").exists());
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancellation_leaves_the_lease_when_the_slot_is_busy() {
    let dir = tmp_dir("busy");
    let path = dir.join("payment_request.json");
    write_req(&path, "A");
    let slot = crate::policy::PaymentSlot::try_acquire(&dir).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            drop(CancelOnDrop {
                id: "A",
                path: &path,
                armed: true,
            })
        });
    });
    assert_eq!(slot.pending_id().unwrap().as_deref(), Some("A"));
    drop(slot);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn settlement_keeps_the_original_root_when_the_active_signer_is_a_subaccount() {
    use serde_json::json;
    const MARKER: &str = "KURA_PAYMENT_TEST_HOME";
    let Some(home) = std::env::var_os(MARKER) else {
        let home = tmp_dir("owner");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env("HOME", &home)
            .env("KURA_TEST_HOME", &home)
            .env(MARKER, &home)
            .output()
            .unwrap();
        let ran = crate::policy::data_dir_in(&home).exists();
        fs::remove_dir_all(home).unwrap();
        assert!(
            ran && out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    };
    let dir = crate::policy::data_dir_in(Path::new(&home));
    assert_eq!(data_dir().unwrap(), dir);
    fs::create_dir(&dir).unwrap();
    let wallet = dir.join("wallet.enc");
    use crate::wallet::tests::{signed_wallet_with_seal, SUB};
    let (signed, seal) = signed_wallet_with_seal();
    fs::write(&wallet, signed.to_string()).unwrap();
    fs::write(dir.join("seal.json"), seal.to_string()).unwrap();
    let chain = crate::chain::active_chain().chain_id;
    fs::write(
        heartbeat_path().unwrap(),
        json!({"ts": now_secs(), "capabilities": [crate::policy::CAPABILITY_TAINT_V1]}).to_string(),
    )
    .unwrap();
    let claimed = request::write_x402_request_with_owner("payee", "1", "", "", None, chain, &[]).unwrap();
    let req: PaymentRequest =
        serde_json::from_slice(&fs::read(request_path().unwrap()).unwrap()).unwrap();
    assert_eq!(req.id, claimed.id);
    assert_eq!(req.result_protocol, 2);
    assert_eq!((req.account, req.from.as_str()), (2, SUB));
    fs::write(wallet, json!({"address":"replacement"}).to_string()).unwrap();
    record_settlement(chain, "old", "", false).unwrap();
    record_settlement_with_owner(
        chain,
        "new",
        "tx",
        true,
        Some(SUB),
        claimed.root_owner.as_deref(),
    )
    .unwrap();
    let entries: serde_json::Value =
        serde_json::from_slice(&fs::read(settlements_path(chain).unwrap()).unwrap()).unwrap();
    assert_eq!(
        entries,
        json!([
            {"nonce":"old","tx":"","success":false},
            {"nonce":"new","tx":"tx","success":true,"authorizer":SUB,"root_owner":signed["address"]}
        ])
    );
}

#[test]
fn in_flight_payment_and_heartbeats_handle_mid_flight_folder_switch() {
    use serde_json::json;
    const MARKER: &str = "KURA_PAYMENT_SWITCH_TEST_HOME";
    let Some(home) = std::env::var_os(MARKER) else {
        let home = tmp_dir("switch");
        let legacy = home.join(".jigap");
        fs::create_dir_all(legacy.join(crate::policy::AGENTS_DIR)).unwrap();
        let (signed, seal) = crate::wallet::tests::signed_wallet_with_seal();
        fs::write(legacy.join("wallet.enc"), signed.to_string()).unwrap();
        fs::write(legacy.join("seal.json"), seal.to_string()).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env("HOME", &home)
            .env("KURA_TEST_HOME", &home)
            .env(MARKER, &home)
            .env(crate::policy::AGENT_ENV, "codex")
            .output()
            .unwrap();
        fs::remove_dir_all(home).unwrap();
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    };
    let home = PathBuf::from(&home);
    let legacy = home.join(".jigap");
    let kura = home.join(".kura");
    assert_eq!(data_dir().unwrap(), legacy);

    write_mcp_heartbeat("test-client").unwrap();
    crate::agent::write_alive();
    assert!(legacy.join("mcp_alive.json").exists());
    assert!(legacy.join("agents/codex.alive.json").exists());

    let chain = crate::chain::active_chain_in(&legacy).chain_id;
    fs::write(
        legacy.join("app_alive.json"),
        json!({"ts": now_secs(), "capabilities": [crate::policy::CAPABILITY_TAINT_V1]}).to_string(),
    )
    .unwrap();
    let claimed = request::write_x402_request_with_owner("payee", "1", "", "", None, chain, &[]).unwrap();
    assert_eq!(claimed.dir, legacy);

    // 대기 중 ~/.kura/wallet.enc가 생겨 data_dir()이 전환돼도 진행 중인 결제는 claimed.dir(~/.jigap)을 유지한다.
    fs::create_dir_all(kura.join(crate::policy::AGENTS_DIR)).unwrap();
    fs::write(kura.join("wallet.enc"), "{}").unwrap();
    assert_eq!(data_dir().unwrap(), kura);

    let rt = tokio::runtime::Runtime::new().unwrap();
    write_attempt(&legacy, &claimed.id, "done", "approved", "0xLegacyTx");
    let res = rt
        .block_on(await_result_at(&claimed.dir, &claimed.id, Duration::ZERO))
        .expect("claimed.dir의 결과를 받아야 한다");
    assert_eq!(res.tx_hash, "0xLegacyTx");

    let rec = SettlementRecord {
        chain_id: chain,
        nonce: "0xN".into(),
        tx: "0xSettle".into(),
        success: true,
        authorizer: None,
        root_owner: None,
    };
    record_settlement_receipt_in(&claimed.dir, &rec, None).unwrap();
    let settle_name = crate::policy::chain_file_name(chain, "x402_settlements");
    assert!(legacy.join(&settle_name).exists());
    assert!(!kura.join(&settle_name).exists());

    // 하트비트 갱신·종료 시 이전 ~/.jigap의 생존 파일이 잔류하지 않는다.
    write_mcp_heartbeat("test-client").unwrap();
    crate::agent::write_alive();
    assert!(!legacy.join("mcp_alive.json").exists());
    assert!(kura.join("mcp_alive.json").exists());
    assert!(!legacy.join("agents/codex.alive.json").exists());
    assert!(kura.join("agents/codex.alive.json").exists());

    clear_mcp_heartbeat();
    crate::agent::clear_alive();
    assert!(!kura.join("mcp_alive.json").exists());
    assert!(!kura.join("agents/codex.alive.json").exists());
}
