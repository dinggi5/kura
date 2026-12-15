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
}

/// `kind`/`resource`가 없는 구버전 요청 파일의 기본값을 검증한다.
#[test]
fn legacy_request_defaults_to_transfer() {
    let json = r#"{"id":"1","token":"USDC","to":"0xabc","amount":"1","memo":"","created":1}"#;
    let r: PaymentRequest = serde_json::from_str(json).unwrap();
    assert_eq!(r.kind, "transfer");
    assert_eq!(r.resource, "");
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
fn new_id_is_nonempty() {
    assert!(!new_id().is_empty());
}

/// `claim_request_file`의 single-flight 보장과 임시 파일 미잔류를 검증한다.
#[test]
fn claim_request_is_single_flight() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-claim-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("payment_request.json");
    let _ = fs::remove_file(&path);

    assert!(claim_request_file(&path, b"first").is_ok());
    assert!(claim_request_file(&path, b"second").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "first");

    let _ = fs::remove_file(&path);
    assert!(claim_request_file(&path, b"third").is_ok());
    assert!(claim_request_file(&path, b"fourth").is_err());
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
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
    let r = await_result_with(
        &dir,
        "A",
        Duration::ZERO,
        Duration::from_secs(1),
        |_, _| crate::policy::RemoveOutcome::IoError,
    )
    .await
    .expect("회수 실패 시 None 이 아니라 unknown 을 반환해야 한다");
    assert_eq!(r.status, "unknown");
    assert!(r.tx_hash.is_empty());

    // failed·handed 기록은 요청 파일이 재승인 가능 상태로 남으므로 동일하게 unknown 을 반환한다.
    for state in [
        crate::policy::ATTEMPT_FAILED,
        crate::policy::ATTEMPT_HANDED,
    ] {
        write_attempt(&dir, "A", state, "", "");
        let r = await_result_with(
            &dir,
            "A",
            Duration::ZERO,
            Duration::from_secs(1),
            |_, _| crate::policy::RemoveOutcome::IoError,
        )
        .await
        .expect("재승인 가능 상태에서도 회수 실패는 unknown 이어야 한다");
        assert_eq!(r.status, "unknown");
    }

    // 이미 완료된 시도 기록이 있으면 회수 실패와 무관하게 최종 결과를 반환한다.
    write_attempt(&dir, "A", crate::policy::ATTEMPT_DONE, "approved", "0xDone");
    let r = await_result_with(
        &dir,
        "A",
        Duration::ZERO,
        Duration::from_secs(1),
        |_, _| crate::policy::RemoveOutcome::IoError,
    )
    .await
    .unwrap();
    assert_eq!((r.status.as_str(), r.tx_hash.as_str()), ("approved", "0xDone"));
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
    assert!(req_path.exists(), "회수 실패한 요청 파일은 그대로 남아 있다");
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
            assert!(!res.exists());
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
