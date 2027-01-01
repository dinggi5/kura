// 격리 자동화 워커 실행 루프 통합 테스트.
// 로컬 목 x402 서버와 가짜 지갑 앱(파일 IPC)을 띄워 가격 상한 건너뛰기·무인 보류/차단·키 없음 차단·
// `kura-worker` 서명 무인 요청 → EIP-3009 결제 → 실행 기록까지 실제 네트워크 루프로 검증한다.
#![cfg(unix)]

use alloy::primitives::{address, Address, Signature, B256, U256};
use alloy::signers::local::PrivateKeySigner;
use alloy::signers::SignerSync;
use alloy::sol;
use alloy::sol_types::{eip712_domain, SolStruct};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use kura_mcp::fetch::FetchRequest;
use kura_mcp::flow::X402Options;
use kura_mcp::payment::{self, PaymentRequest};
use kura_mcp::policy::{self, worker::*};
use kura_mcp::worker::{execute_target_in, ResolvedTarget};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const USDC_ADDRESS: Address = address!("0x036CbD53842c5426634e7929541eC2318f3dCF7e");
const CHAIN_ID: u64 = 84_532;
const PAY_TO: &str = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";
const AMOUNT: &str = "10000"; // 0.01 USDC
const PAID_BODY: &str = "{\"price\":42}";

// 환경변수(HOME 등)는 프로세스 전역이라 이 파일의 테스트는 한 번에 하나씩 돈다.
static SERIAL: Mutex<()> = Mutex::new(());

sol! {
    struct TransferWithAuthorization {
        address from;
        address to;
        uint256 value;
        uint256 validAfter;
        uint256 validBefore;
        bytes32 nonce;
    }
}

struct Env {
    home: PathBuf,
    dir: PathBuf,
    wallet: PrivateKeySigner,
    worker: PrivateKeySigner,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn heartbeat(dir: &Path, caps: &[&str]) {
    let body = json!({"ts": payment::now_secs(), "capabilities": caps});
    std::fs::write(dir.join("app_alive.json"), body.to_string()).unwrap();
}

fn setup(with_worker_key: bool) -> Env {
    let home = std::env::temp_dir().join(format!("kura-worker-it-{}", payment::new_id()));
    let dir = policy::data_dir_in(&home);
    std::fs::create_dir_all(dir.join(policy::AGENTS_DIR)).unwrap();
    let wallet = PrivateKeySigner::random();
    let worker = PrivateKeySigner::random();
    std::fs::write(
        dir.join("wallet.enc"),
        json!({"address": wallet.address().to_string()}).to_string(),
    )
    .unwrap();
    if with_worker_key {
        let key = json!({
            "v": policy::AGENT_KEY_VERSION,
            "id": policy::WORKER_AGENT_ID,
            "secret": format!("0x{}", alloy::hex::encode(worker.to_bytes())),
        });
        let path = policy::agent_key_path(&dir, policy::WORKER_AGENT_ID).unwrap();
        std::fs::write(&path, key.to_string()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::env::set_var("HOME", &home);
    std::env::set_var("KURA_CHAIN_ID", CHAIN_ID.to_string());
    std::env::set_var("KURA_LANG", "en");
    // 지정 id가 환경변수보다 우선하는지 함께 확인한다.
    std::env::set_var("KURA_AGENT", "codex");
    std::env::set_var("NO_PROXY", "127.0.0.1");
    Env {
        home,
        dir,
        wallet,
        worker,
    }
}

/// 결제 헤더가 없으면 402(V2), 있으면 정산 증빙과 함께 200을 돌려주는 목 서버.
fn spawn_mock() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/data", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let (count, res_url) = (hits.clone(), url.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            count.fetch_add(1, Ordering::SeqCst);
            let req = read_head(&mut s);
            let paid = req.lines().any(|l| {
                l.split_once(':')
                    .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("payment-signature"))
            });
            let resp = if paid {
                let tx = format!("0x{}", "ab".repeat(32));
                let receipt = json!({"success": true, "transaction": tx, "network": format!("eip155:{CHAIN_ID}"), "amount": AMOUNT});
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nPAYMENT-RESPONSE: {}\r\nConnection: close\r\n\r\n{PAID_BODY}",
                    PAID_BODY.len(),
                    B64.encode(receipt.to_string())
                )
            } else {
                let pr = format!(
                    r#"{{"x402Version":2,"error":"Payment required","resource":{{"url":"{res_url}","description":"price","mimeType":""}},"accepts":[{{"scheme":"exact","network":"eip155:{CHAIN_ID}","amount":"{AMOUNT}","asset":"{USDC_ADDRESS:?}","payTo":"{PAY_TO}","maxTimeoutSeconds":300,"extra":{{"name":"USDC","version":"2"}}}}]}}"#
                );
                format!(
                    "HTTP/1.1 402 Payment Required\r\nContent-Type: application/json\r\nContent-Length: 2\r\npayment-required: {}\r\nConnection: close\r\n\r\n{{}}",
                    B64.encode(pr)
                )
            };
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
        }
    });
    (url, hits)
}

fn read_head(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn sign_payment(signer: &PrivateKeySigner) -> kura_mcp::x402::X402Payment {
    let nonce = B256::from_slice(&PrivateKeySigner::random().to_bytes()[..]);
    let valid_before = U256::from(payment::now_secs() + 600);
    let domain = eip712_domain! {
        name: "USDC",
        version: "2",
        chain_id: CHAIN_ID,
        verifying_contract: USDC_ADDRESS,
    };
    let order = TransferWithAuthorization {
        from: signer.address(),
        to: Address::from_str(PAY_TO).unwrap(),
        value: U256::from_str(AMOUNT).unwrap(),
        validAfter: U256::ZERO,
        validBefore: valid_before,
        nonce,
    };
    let sig = signer
        .sign_hash_sync(&order.eip712_signing_hash(&domain))
        .unwrap();
    let mut bytes = [0u8; 65];
    bytes[..32].copy_from_slice(&sig.r().to_be_bytes::<32>());
    bytes[32..64].copy_from_slice(&sig.s().to_be_bytes::<32>());
    bytes[64] = 27 + sig.v() as u8;
    kura_mcp::x402::X402Payment {
        signature: format!("0x{}", alloy::hex::encode(bytes)),
        authorization: kura_mcp::x402::X402Authorization {
            from: signer.address().to_string(),
            to: PAY_TO.into(),
            value: AMOUNT.into(),
            valid_after: "0".into(),
            valid_before: valid_before.to_string(),
            nonce: nonce.to_string(),
        },
    }
}

/// 요청 서명이 `kura-worker` 키로 무인 플래그까지 묶였는지 복구해 확인한다.
fn worker_signed(req: &PaymentRequest, worker: Address) -> bool {
    let Some(sig) = &req.agent_sig else {
        return false;
    };
    let fields = policy::RequestFields {
        id: &req.id,
        created: req.created,
        kind: &req.kind,
        token: &req.token,
        to: &req.to,
        amount: &req.amount,
        memo: &req.memo,
        resource: &req.resource,
        chain_id: req.chain_id,
        account: req.account,
        from: &req.from,
        project: &req.project,
        taint: &req.taint,
        headless_auto_only: req.headless_auto_only,
    };
    let msg = policy::request_message(&fields);
    sig.id == policy::WORKER_AGENT_ID
        && Signature::from_str(&sig.sig)
            .ok()
            .and_then(|s| s.recover_address_from_msg(&msg).ok())
            == Some(worker)
}

/// 무인 요청만 승인하는 가짜 지갑 앱. 사람 승인 요청이 오면 실패로 표시한다.
fn spawn_app(env: &Env, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<Vec<bool>> {
    let (dir, wallet, worker) = (env.dir.clone(), env.wallet.clone(), env.worker.address());
    std::thread::spawn(move || {
        let mut seen = Vec::new();
        let path = dir.join("payment_request.json");
        while !stop.load(Ordering::SeqCst) {
            heartbeat(
                &dir,
                &[policy::CAPABILITY_TAINT_V1, policy::CAPABILITY_HEADLESS_AUTO_V1],
            );
            if let Ok(raw) = std::fs::read(&path) {
                let req: PaymentRequest = serde_json::from_slice(&raw).unwrap();
                seen.push(req.headless_auto_only && worker_signed(&req, worker));
                let result = json!({"id": req.id, "status": "approved", "tx_hash": "", "detail": "", "x402": sign_payment(&wallet)});
                std::fs::remove_file(&path).unwrap();
                std::fs::write(dir.join("result.tmp"), result.to_string()).unwrap();
                std::fs::rename(dir.join("result.tmp"), dir.join("payment_result.json")).unwrap();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    })
}

fn rule(max: &str) -> WorkerRule {
    WorkerRule {
        id: "price".into(),
        name: "Price check".into(),
        enabled: true,
        chain_id: CHAIN_ID,
        trigger: WorkerTrigger::Interval { every_secs: 600 },
        target: WorkerTarget::Url {
            url: "https://api.example.com/data".into(),
            method: WorkerHttpMethod::Get,
            body: None,
        },
        max_price_usdc: max.into(),
        notify: NotifyPolicy::OnChange,
        memo: String::new(),
        created_at: 0,
        updated_at: 0,
    }
}

// 운영 경로와 같은 선택지에서 로컬 목 서버에 닿도록 공개 HTTPS 강제만 끈다.
fn opts(max_micro: u64) -> X402Options {
    X402Options {
        project: String::new(),
        fresh: true,
        max_price_micro_usdc: Some(max_micro),
        headless_auto_only: true,
        agent_id_override: Some(policy::WORKER_AGENT_ID.into()),
        require_public_https: false,
        submit_mark: None,
    }
}

fn target(url: &str) -> ResolvedTarget {
    ResolvedTarget {
        url: url.into(),
        request: FetchRequest::get(),
    }
}

fn run(env: &Env, url: &str, max: &str) -> WorkerRunRecord {
    let r = rule(max);
    let (micro, _) = parse_usdc_micro_units(max).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(execute_target_in(
        &env.dir,
        &r,
        WorkerRunTrigger::Scheduled,
        CHAIN_ID,
        target(url),
        &opts(micro),
    ))
}

#[test]
fn over_price_skips_before_asking_the_app() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let (url, hits) = spawn_mock();
    let rec = run(&env, &url, "0.005");
    assert_eq!(rec.status, WorkerRunStatus::SkippedPrice, "{rec:?}");
    assert_eq!(rec.quoted_usdc.as_deref(), Some("0.01"));
    assert_eq!(rec.paid_usdc, None);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(!env.dir.join("payment_request.json").exists());
    let runs = read_worker_runs_in(&env.dir).unwrap();
    assert_eq!(runs.runs.len(), 1);
}

#[test]
fn headless_holds_when_app_is_down_and_blocks_without_capability() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let (url, _) = spawn_mock();
    let rec = run(&env, &url, "0.05");
    assert_eq!(rec.status, WorkerRunStatus::PausedLocked, "{rec:?}");
    assert!(rec.detail.starts_with(HEADLESS_PAUSED_LOCKED_PREFIX));

    heartbeat(&env.dir, &[policy::CAPABILITY_TAINT_V1]);
    let rec = run(&env, &url, "0.05");
    assert_eq!(rec.status, WorkerRunStatus::Blocked, "{rec:?}");
    assert!(rec.detail.starts_with(HEADLESS_BLOCKED_PREFIX));
    assert!(!env.dir.join("payment_request.json").exists());
    let runs = read_worker_runs_in(&env.dir).unwrap();
    assert_eq!(runs.runs[0].status, WorkerRunStatus::Blocked, "최신 기록이 맨 앞");
}

#[test]
fn missing_worker_key_sends_nothing() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(false);
    heartbeat(
        &env.dir,
        &[policy::CAPABILITY_TAINT_V1, policy::CAPABILITY_HEADLESS_AUTO_V1],
    );
    let (url, hits) = spawn_mock();
    let rec = run(&env, &url, "0.05");
    assert_eq!(rec.status, WorkerRunStatus::Error, "{rec:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 0, "키가 없으면 판매자에게 묻지도 않는다");
}

#[test]
fn chain_mismatch_sends_nothing() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let (url, hits) = spawn_mock();
    let r = rule("0.05");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rec = rt.block_on(execute_target_in(
        &env.dir,
        &r,
        WorkerRunTrigger::Manual,
        policy::BASE_MAINNET_ID,
        target(&url),
        &opts(50_000),
    ));
    assert_eq!(rec.status, WorkerRunStatus::Error);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn signed_headless_request_pays_and_records() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let stop = Arc::new(AtomicBool::new(false));
    let app = spawn_app(&env, stop.clone());
    std::thread::sleep(Duration::from_millis(50));
    let (url, _) = spawn_mock();

    let first = run(&env, &url, "0.05");
    let second = run(&env, &url, "0.05");
    stop.store(true, Ordering::SeqCst);
    let seen = app.join().unwrap();

    assert_eq!(seen, vec![true, true], "무인 플래그와 워커 서명이 함께 와야 한다");
    assert_eq!(first.status, WorkerRunStatus::Ok, "{first:?}");
    assert_eq!(first.paid_usdc.as_deref(), Some("0.01"));
    assert_eq!(first.http_status, Some(200));
    assert!(first.settlement_tx.is_some());
    assert!(first.changed && first.should_notify);
    assert_eq!(second.status, WorkerRunStatus::Ok);
    assert_eq!(second.body_sha256, first.body_sha256);
    assert!(!second.changed && !second.should_notify, "같은 본문은 변경 알림이 없다");
    let runs = read_worker_runs_in(&env.dir).unwrap();
    assert_eq!(runs.runs.len(), 2);
    assert_eq!(runs.runs[0].run_id, second.run_id);
}

/// 서명을 받으면 그 순간의 실행 표식을 보관하고 응답 없이 끊는 판매자.
fn spawn_dropping_mock(dir: PathBuf) -> (String, Arc<Mutex<Vec<WorkerRunStart>>>) {
    let (real, _) = spawn_mock();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/data", listener.local_addr().unwrap());
    let marks = Arc::new(Mutex::new(Vec::new()));
    let seen = marks.clone();
    let (upstream, own) = (real, url.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            let head = read_head(&mut s);
            if head.to_ascii_lowercase().contains("payment-signature") {
                seen.lock().unwrap().extend(read_worker_runs_in(&dir).unwrap().in_flight);
                continue;
            }
            let addr = upstream.trim_start_matches("http://").trim_end_matches("/data");
            let mut up = TcpStream::connect(addr).unwrap();
            up.write_all(head.as_bytes()).unwrap();
            let mut body = Vec::new();
            let _ = up.read_to_end(&mut body);
            let text = String::from_utf8(body).unwrap();
            let fixed = text
                .lines()
                .map(|l| match l.strip_prefix("payment-required: ") {
                    Some(b) => {
                        let raw = String::from_utf8(B64.decode(b.trim()).unwrap()).unwrap();
                        format!("payment-required: {}", B64.encode(raw.replace(&upstream, &own)))
                    }
                    None => l.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\r\n");
            let _ = s.write_all(fixed.as_bytes());
        }
    });
    (url, marks)
}

#[test]
fn unanswered_payments_leave_a_mark_then_halt_the_rule() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let stop = Arc::new(AtomicBool::new(false));
    let app = spawn_app(&env, stop.clone());
    std::thread::sleep(Duration::from_millis(50));
    let (url, marks) = spawn_dropping_mock(env.dir.clone());

    let first = run(&env, &url, "0.05");
    let after_first = read_worker_runs_in(&env.dir).unwrap();
    let second = run(&env, &url, "0.05");
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();

    assert_eq!(first.status, WorkerRunStatus::Uncertain, "{first:?}");
    assert_eq!(second.status, WorkerRunStatus::Uncertain, "{second:?}");
    let marks = marks.lock().unwrap();
    assert_eq!(marks[0].run_id, first.run_id, "서명이 나갈 때 이미 표식이 있어야 한다");
    assert_eq!(marks[0].amount_usdc, "0.01");
    assert!(!after_first.is_halted(&rule("0.05")));
    let runs = read_worker_runs_in(&env.dir).unwrap();
    assert!(runs.in_flight.is_empty());
    assert!(runs.is_halted(&rule("0.05")));
    assert!(second.should_notify && second.summary.contains("stopped"), "{second:?}");
}

#[test]
fn unwritable_run_record_stops_before_the_signature_leaves() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let stop = Arc::new(AtomicBool::new(false));
    let app = spawn_app(&env, stop.clone());
    std::thread::sleep(Duration::from_millis(50));
    let (url, hits) = spawn_mock();
    std::fs::create_dir(env.dir.join("worker_runs.json")).unwrap();
    let rec = run(&env, &url, "0.05");
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();
    assert_eq!(rec.status, WorkerRunStatus::Error, "{rec:?}");
    assert_eq!(rec.paid_usdc, None);
    assert_eq!(hits.load(Ordering::SeqCst), 1, "견적만 묻고 서명은 보내지 않는다");
}

#[test]
fn production_options_refuse_plain_http_before_connecting() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = setup(true);
    let (url, hits) = spawn_mock();
    let mut o = opts(50_000);
    o.require_public_https = true;
    let r = rule("0.05");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rec = rt.block_on(execute_target_in(
        &env.dir,
        &r,
        WorkerRunTrigger::Manual,
        CHAIN_ID,
        target(&url),
        &o,
    ));
    assert_eq!(rec.status, WorkerRunStatus::Error, "{rec:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let https_local = target(&url.replace("http://", "https://"));
    let rec = rt.block_on(execute_target_in(
        &env.dir,
        &r,
        WorkerRunTrigger::Manual,
        CHAIN_ID,
        https_local,
        &o,
    ));
    assert_eq!(rec.status, WorkerRunStatus::Error, "{rec:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 0, "루프백은 HTTPS여도 막는다");
}
