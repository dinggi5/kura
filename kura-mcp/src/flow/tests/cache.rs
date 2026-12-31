// 응답 캐시 적중·우회와 판매자 빈도 한도를 실제 x402 흐름으로 확인한다.

use super::contract::{challenge, requirement, Contract};
use super::resilience::isolated_home;
use super::*;
use crate::cache::{self, CachedResponse, Scope, CACHE_VERSION};
use crate::chain::{active_chain, BASE_SEPOLIA};
use crate::{policy, taint};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;

const ADDRESS: &str = "0x1111111111111111111111111111111111111111";
const PAY_TO: &str = "0x209693bc6afc0c5328ba36faf03c514ef312287c";
const LIMIT: Duration = Duration::from_secs(8);
const BODY: &str = "{\"tide\":\"high\",\"more\":\"https://elsewhere.example/pay\"}";

fn wallet_ready(dir: &Path) {
    wallet_of(dir, ADDRESS);
}

fn wallet_of(dir: &Path, address: &str) {
    fs::write(
        dir.join("wallet.enc"),
        json!({ "address": address }).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("app_alive.json"),
        json!({"ts": payment::now_secs(), "capabilities": [policy::CAPABILITY_TAINT_V1]})
            .to_string(),
    )
    .unwrap();
}

fn seed(dir: &Path, url: &str) -> Scope {
    let scope = Scope::current(url, &FetchRequest::get())
        .unwrap()
        .expect("지갑이 준비된 평문 GET");
    let now = payment::now_secs();
    let rec = CachedResponse {
        v: CACHE_VERSION,
        chain_id: scope.chain_id,
        owner: scope.owner.clone(),
        from: scope.from.clone(),
        agent: scope.agent.clone(),
        url: scope.url.clone(),
        stored_at: now - 5,
        expires_at: now + 300,
        status: 200,
        content_type: "application/json".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body_b64: B64.encode(BODY),
        sha256: alloy::hex::encode(Sha256::digest(BODY)),
        bytes: BODY.len() as u64,
        amount: "0.25".into(),
        pay_to: PAY_TO.into(),
        origin: "http://127.0.0.1".into(),
    };
    cache::store_in(&dir.join(policy::CACHE_DIR), &rec, now).unwrap();
    scope
}

fn savings(dir: &Path) -> Vec<policy::SavingEntry> {
    fs::read_to_string(dir.join(policy::savings_file_name(active_chain().chain_id)))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

async fn run(url: &str, request: &FetchRequest, opts: &X402Options) -> Result<X402Result, String> {
    timeout(LIMIT, run_x402_with(url, request, None, None, opts))
        .await
        .expect("x402 흐름이 끝나지 않았다")
}

#[tokio::test]
async fn cache_hit_answers_offline_and_still_records_its_source() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide?day=1", listener.local_addr().unwrap());
    let scope = seed(&dir, &url);
    let opts = X402Options {
        project: "port report".into(),
        fresh: false,
        ..Default::default()
    };
    let out = run(&url, &FetchRequest::get(), &opts).await.unwrap();
    assert_no_retry(&listener);
    assert!(out.agent.is_none());
    let json = out.outcome.to_json();
    assert_eq!(json["status"], "cached");
    assert_eq!(json["cached"], true);
    assert_eq!(json["paid"], false);
    assert_eq!(json["payment"], PAYMENT_NONE);
    assert_eq!(json["saved"], "0.25");
    assert_eq!(json["asset"], "USDC");
    assert_eq!(json["pay_to"], PAY_TO);
    assert_eq!(json["body"], BODY);
    assert_eq!(json["content_type"], "application/json");
    assert!(json["expires_at"].as_u64().unwrap() > json["cached_at"].as_u64().unwrap());

    // 적중한 본문이 안내한 다른 origin이 출처 기록에 남아야 다음 결제 판정이 이를 본다.
    let elsewhere = reqwest::Url::parse("https://elsewhere.example/pay").unwrap();
    let check = taint::referring_origins(Some(&scope.owner), &elsewhere);
    assert!(
        check
            .sources
            .iter()
            .any(|s| s.as_str().starts_with("http://127.0.0.1")),
        "{:?}",
        check.sources
    );

    let rows = savings(&dir);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].project, "port report");
    assert_eq!(rows[0].amount, "0.25");
    assert!(!rows[0].url.contains("day=1"));
}

#[tokio::test]
async fn cache_hit_is_withheld_when_its_source_cannot_be_recorded() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide", listener.local_addr().unwrap());
    seed(&dir, &url);
    fs::write(dir.join(policy::TAINT_DIR_NAME), b"not a directory").unwrap();
    let err = match run(&url, &FetchRequest::get(), &X402Options::default()).await {
        Ok(_) => panic!("출처를 기록하지 못한 응답이 전달됐다"),
        Err(e) => e,
    };
    assert_eq!(err, taint::unavailable());
    assert!(!err.contains("tide"));
    assert_no_retry(&listener);
    assert!(savings(&dir).is_empty());
}

#[tokio::test]
async fn fresh_and_non_plain_requests_go_to_the_seller() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide", listener.local_addr().unwrap());
    seed(&dir, &url);
    let rx = serve_mock(
        listener.try_clone().unwrap(),
        vec![
            http("200 OK", "", "{\"fresh\":1}"),
            http("200 OK", "", "{\"posted\":1}"),
        ],
    );
    let fresh = X402Options {
        project: String::new(),
        fresh: true,
        ..Default::default()
    };
    let out = run(&url, &FetchRequest::get(), &fresh).await.unwrap();
    assert_eq!(out.outcome.to_json()["body"], "{\"fresh\":1}");
    assert_eq!(rx.recv_timeout(LIMIT).unwrap().method, "GET");

    let out = run(&url, &sample_request(), &X402Options::default())
        .await
        .unwrap();
    assert_eq!(out.outcome.to_json()["body"], "{\"posted\":1}");
    assert_eq!(rx.recv_timeout(LIMIT).unwrap().method, "POST");
    assert!(savings(&dir).is_empty());

    // 저장된 응답은 우회 뒤에도 그대로 남아 다음 평문 GET에 쓰인다.
    let out = run(&url, &FetchRequest::get(), &X402Options::default())
        .await
        .unwrap();
    assert_eq!(out.outcome.to_json()["status"], "cached");
    assert_no_retry(&listener);
}

#[tokio::test]
async fn invalid_project_names_stop_before_any_request() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide", listener.local_addr().unwrap());
    for bad in [" padded", "line\nbreak", &"x".repeat(65)] {
        let opts = X402Options {
            project: bad.to_string(),
            fresh: false,
            ..Default::default()
        };
        assert!(run(&url, &FetchRequest::get(), &opts).await.is_err());
    }
    assert_no_retry(&listener);
}

fn signed_history(dir: &Path, origin: &str, n: usize) {
    let now = payment::now_secs();
    let rows: Vec<policy::HistoryEntry> = (0..n)
        .map(|i| policy::HistoryEntry {
            ts: now - i as u64,
            token: "USDC".into(),
            to: PAY_TO.into(),
            amount: "0.25".into(),
            status: "signed".into(),
            from: ADDRESS.into(),
            origin: origin.into(),
            ..Default::default()
        })
        .collect();
    let name = policy::account_file_name(
        &policy::chain_file_name(active_chain().chain_id, "history"),
        0,
    );
    fs::write(dir.join(name), serde_json::to_vec(&rows).unwrap()).unwrap();
}

async fn reject_when_asked(dir: &Path) {
    let path = dir.join("payment_request.json");
    while !path.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let req: payment::PaymentRequest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let result =
        json!({"id": req.id, "status": "rejected", "tx_hash": "", "detail": "", "x402": null});
    fs::remove_file(path).unwrap();
    fs::write(dir.join("result.tmp"), result.to_string()).unwrap();
    fs::rename(dir.join("result.tmp"), dir.join("payment_result.json")).unwrap();
}

#[tokio::test]
async fn tenth_payment_to_one_seller_within_a_minute_never_reaches_approval() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/paid");
    let origin = format!("http://{addr}");
    let required = requirement(active_chain(), 2, &url);
    let rx = serve_mock(
        listener.try_clone().unwrap(),
        vec![
            challenge(&required),
            challenge(&required),
            challenge(&required),
        ],
    );
    let (get, plain) = (FetchRequest::get(), X402Options::default());

    signed_history(&dir, &origin, 10);
    let err = match run(&url, &FetchRequest::get(), &X402Options::default()).await {
        Ok(_) => panic!("한도를 넘은 결제가 승인 단계로 갔다"),
        Err(e) => e,
    };
    assert!(err.contains("Nothing was paid"), "{err}");
    assert!(!dir.join("payment_request.json").exists());
    rx.recv_timeout(LIMIT).unwrap();

    // 다른 판매자 기록은 세지 않는다.
    signed_history(&dir, "https://other.example", 10);
    let (out, ()) = tokio::join!(run(&url, &get, &plain), reject_when_asked(&dir));
    assert_eq!(out.unwrap().outcome.to_json()["status"], "rejected");
    rx.recv_timeout(LIMIT).unwrap();

    // 아홉 번째까지는 승인 창으로 간다.
    signed_history(&dir, &origin, 9);
    let (out, ()) = tokio::join!(run(&url, &get, &plain), reject_when_asked(&dir));
    assert_eq!(out.unwrap().outcome.to_json()["status"], "rejected");
    rx.recv_timeout(LIMIT).unwrap();
    assert_no_retry(&listener);
}

async fn approve_when_asked(dir: &Path, payload: &serde_json::Value) {
    let path = dir.join("payment_request.json");
    while !path.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let req: payment::PaymentRequest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let result =
        json!({"id": req.id, "status": "approved", "tx_hash": "", "detail": "", "x402": payload});
    fs::remove_file(path).unwrap();
    fs::write(dir.join("result.tmp"), result.to_string()).unwrap();
    fs::rename(dir.join("result.tmp"), dir.join("payment_result.json")).unwrap();
}

/// 결제 재요청 응답과, 결제 흐름이 캐시 판단에 넘겨받을 같은 응답의 헤더.
fn settled(case: &Contract) -> (String, reqwest::header::HeaderMap) {
    let auth = &case.payload["authorization"];
    let receipt = json!({
        "success": true, "transaction": format!("0x{}", "12".repeat(32)),
        "network": active_chain().x402_network_caip2, "payer": auth["from"], "amount": auth["value"],
    });
    let proof = B64.encode(receipt.to_string());
    let answer = http(
        "200 OK",
        &format!(
            "Cache-Control: max-age=120\r\n{}: {proof}\r\n",
            case.response
        ),
        BODY,
    );
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("cache-control", "max-age=120".parse().unwrap());
    headers.insert("content-type", "application/json".parse().unwrap());
    headers.insert("payment-response", proof.parse().unwrap());
    (answer, headers)
}

fn cache_files(dir: &Path) -> usize {
    fs::read_dir(dir.join(policy::CACHE_DIR)).map_or(0, |rd| rd.count())
}

#[tokio::test]
async fn settled_direct_response_is_kept_and_served_next_time() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide", listener.local_addr().unwrap());
    let case = Contract::new(active_chain(), 2, &url);
    wallet_of(&dir, &case.signer.to_string());
    let (answer, headers) = settled(&case);
    let rx = serve_mock(
        listener.try_clone().unwrap(),
        vec![challenge(&case.required), answer],
    );
    let nonce = case.payload["authorization"]["nonce"].as_str().unwrap();
    cache::note_paid_response(Some(nonce), &headers);
    let (get, plain) = (FetchRequest::get(), X402Options::default());
    let (out, ()) = tokio::join!(
        run(&url, &get, &plain),
        approve_when_asked(&dir, &case.payload)
    );
    let out = out.unwrap().outcome;
    assert_eq!(out.payment_state(), PAYMENT_CONFIRMED);
    rx.recv_timeout(LIMIT).unwrap();
    rx.recv_timeout(LIMIT).unwrap();
    assert!(cache::take_paid_response(nonce).is_none());
    assert_eq!(cache_files(&dir), 1);

    let again = run(&url, &get, &plain).await.unwrap().outcome.to_json();
    assert_eq!(again["status"], "cached");
    assert_eq!(again["saved"], "1.234567");
    assert_eq!(again["body"], BODY);
    assert_no_retry(&listener);
}

#[tokio::test]
async fn redirected_purchase_is_not_kept() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let paid_url = format!("{base}/paid");
    let case = Contract::new(active_chain(), 2, &paid_url);
    wallet_of(&dir, &case.signer.to_string());
    let (answer, headers) = settled(&case);
    let rx = serve_mock(
        listener.try_clone().unwrap(),
        vec![
            http("302 Found", "Location: /paid\r\n", ""),
            challenge(&case.required),
            answer,
        ],
    );
    let nonce = case.payload["authorization"]["nonce"].as_str().unwrap();
    cache::note_paid_response(Some(nonce), &headers);
    let (get, plain) = (FetchRequest::get(), X402Options::default());
    let start = format!("{base}/start");
    let (out, ()) = tokio::join!(
        run(&start, &get, &plain),
        approve_when_asked(&dir, &case.payload)
    );
    assert_eq!(out.unwrap().outcome.payment_state(), PAYMENT_CONFIRMED);
    for _ in 0..3 {
        rx.recv_timeout(LIMIT).unwrap();
    }
    assert_eq!(cache_files(&dir), 0);
    assert_no_retry(&listener);
}

#[tokio::test]
async fn typo_or_broken_agent_key_never_falls_back_to_keyless_cache() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tide", listener.local_addr().unwrap());
    // 키 없는 연결의 캐시를 먼저 심어 둔다.
    seed(&dir, &url);

    // KURA_AGENT 오타는 keyless: 캐시를 반환하지 않고 즉시 Err로 차단한다.
    std::env::set_var(policy::AGENT_ENV, "custom-Bad");
    assert!(run(&url, &FetchRequest::get(), &X402Options::default())
        .await
        .is_err());

    // 유효한 에이전트의 손상 키 파일도 keyless: 캐시로 우회하지 않고 즉시 Err로 차단한다.
    std::env::set_var(policy::AGENT_ENV, "cursor");
    fs::create_dir_all(dir.join(policy::AGENTS_DIR)).unwrap();
    fs::write(policy::agent_key_path(&dir, "cursor").unwrap(), "{broken").unwrap();
    assert!(run(&url, &FetchRequest::get(), &X402Options::default())
        .await
        .is_err());

    std::env::remove_var(policy::AGENT_ENV);
    assert_no_retry(&listener);
}
