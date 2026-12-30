use super::contract::{challenge, requirement, retired_offers, Contract, PAY_TO};
use super::*;
use crate::chain::{active_chain, ChainConfig, BASE_MAINNET, BASE_SEPOLIA};
use crate::{policy, wallet};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::time::timeout;

const TEST_ADDRESS: &str = "0x1111111111111111111111111111111111111111";
const LIMIT: Duration = Duration::from_secs(8);

// 실제 지갑과 병렬 테스트에 영향을 주지 않도록 자식 프로세스에서만 홈과 체인을 바꾼다.
pub(super) fn isolated_home(chains: &[ChainConfig]) -> Option<PathBuf> {
    const MARKER: &str = "KURA_TEST_X402_HOME";
    if let Some(home) = std::env::var_os(MARKER) {
        let dir = policy::data_dir_in(Path::new(&home));
        assert_eq!(wallet::data_dir().unwrap(), dir);
        fs::create_dir(&dir).unwrap();
        return Some(dir);
    }
    let test = std::thread::current();
    for chain in chains {
        let home = std::env::temp_dir().join(format!(
            "kura-x402-{}-{}",
            std::process::id(),
            payment::new_id()
        ));
        fs::create_dir(&home).unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test.name().unwrap()])
            .env(MARKER, &home)
            .env("HOME", &home)
            .env("KURA_TEST_HOME", &home)
            .env("KURA_LANG", "en")
            .env("KURA_CHAIN_ID", chain.chain_id.to_string())
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .output()
            .unwrap();
        let ran = policy::data_dir_in(&home).exists();
        fs::remove_dir_all(home).unwrap();
        assert!(
            ran && output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    None
}

pub(super) fn settlements(dir: &Path, chain: ChainConfig) -> PathBuf {
    dir.join(policy::chain_file_name(chain.chain_id, "x402_settlements"))
}

pub(super) fn read_entries(path: &Path) -> Vec<Value> {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn wallet_ready(dir: &Path, address: &str) {
    fs::write(
        dir.join("wallet.enc"),
        json!({"address": address}).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("app_alive.json"),
        json!({"ts": payment::now_secs(), "capabilities": [policy::CAPABILITY_TAINT_V1]})
            .to_string(),
    )
    .unwrap();
}

async fn reply(dir: &Path, address: &str, url: &str, signed: Option<&Value>) {
    let path = dir.join("payment_request.json");
    while !path.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let req: payment::PaymentRequest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(req.kind, "x402");
    assert_eq!(req.resource, url);
    assert_eq!(req.chain_id, active_chain().chain_id);
    assert_eq!(req.from, address);
    assert_eq!(req.to, PAY_TO);
    assert_eq!(req.token, "USDC");
    assert_eq!(req.amount, "1.234567");
    let status = if signed.is_some() {
        "approved"
    } else {
        "unknown"
    };
    let result =
        json!({"id": req.id, "status": status, "tx_hash": "", "detail": "", "x402": signed});
    fs::remove_file(path).unwrap();
    fs::write(dir.join("result.tmp"), result.to_string()).unwrap();
    fs::rename(dir.join("result.tmp"), dir.join("payment_result.json")).unwrap();
}

pub(super) async fn run_approved(
    dir: &Path,
    case: &Contract,
    url: &str,
    request: &FetchRequest,
) -> Result<X402Result, String> {
    let address = case.signer.to_string();
    wallet_ready(dir, &address);
    let (result, ()) = timeout(LIMIT, async {
        tokio::join!(
            run_x402(url, request, None, None),
            reply(dir, &address, url, Some(&case.payload))
        )
    })
    .await
    .expect("승인 또는 결제 요청이 끝나지 않았다");
    assert!(!dir.join("payment_request.json").exists());
    assert!(dir.join("payment_result.json").exists());
    result
}

fn payment_headers(seen: &Seen) -> Vec<&str> {
    seen.headers
        .iter()
        .filter(|(k, _)| {
            k.eq_ignore_ascii_case("x-payment") || k.eq_ignore_ascii_case("payment-signature")
        })
        .map(|(_, v)| v.as_str())
        .collect()
}

#[tokio::test]
async fn signed_approval_alone_does_not_record_a_settlement() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA, BASE_MAINNET]) else {
        return;
    };
    let url = "https://example.com/data";
    let chain = active_chain();
    let case = Contract::new(chain, 2, url);
    let address = case.signer.to_string();
    wallet_ready(&dir, &address);
    let (id, _) =
        payment::write_x402_request(PAY_TO, "1.234567", "", url, None, chain.chain_id).unwrap();
    timeout(LIMIT, reply(&dir, &address, url, Some(&case.payload)))
        .await
        .unwrap();
    let result = payment::await_result(&id, Duration::ZERO).await.unwrap();
    assert_eq!(result.status, "approved");
    assert!(result.tx_hash.is_empty());
    assert_eq!(
        serde_json::to_value(result.x402.unwrap()).unwrap(),
        case.payload
    );
    assert!(!settlements(&dir, chain).exists());
}

#[tokio::test]
async fn base_approval_reaches_seller_and_records_the_signed_nonce() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA, BASE_MAINNET]) else {
        return;
    };
    let chain = active_chain();
    let mut expected = Vec::new();
    for version in [1, 2] {
        for request in [FetchRequest::get(), sample_request()] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/data?q=1", listener.local_addr().unwrap());
            let case = Contract::new(chain, version, &url);
            let tx = format!("0x{:064x}", expected.len() + 1);
            let mut receipt = json!({"success": true, "transaction": tx});
            if version == 2 {
                receipt["network"] = json!(chain.x402_network_caip2);
                receipt["payer"] = case.payload["authorization"]["from"].clone();
                receipt["amount"] = case.payload["authorization"]["value"].clone();
            }
            let settlement = B64.encode(receipt.to_string());
            let ok = http(
                "200 OK",
                &format!("{}: {settlement}\r\n", case.response),
                "{}",
            );
            let rx = serve_mock(
                listener.try_clone().unwrap(),
                vec![challenge(&case.required), ok],
            );
            let out = run_approved(&dir, &case, &url, &request)
                .await
                .unwrap()
                .outcome;
            let probe = rx.recv_timeout(LIMIT).unwrap();
            let paid = rx.recv_timeout(LIMIT).unwrap();
            assert!(payment_headers(&probe).is_empty());
            assert_eq!(payment_headers(&paid).len(), 1);
            case.verify(paid.header(case.header).unwrap());
            for seen in [&probe, &paid] {
                assert_eq!(seen.method, request.method.as_str());
                assert_eq!(seen.path, "/data?q=1");
                assert_eq!(seen.body, request.body.as_deref().unwrap_or_default());
                for (name, value) in &request.headers {
                    assert_eq!(seen.header(name.as_str()), Some(value.to_str().unwrap()));
                }
            }
            assert_no_retry(&listener);
            assert_eq!(out.payment_state(), PAYMENT_CONFIRMED);
            let result = out.to_json();
            assert_eq!(result["settlement_tx"], tx);
            assert_eq!(
                result["settlement_explorer"],
                format!("{}{tx}", chain.explorer_tx_prefix)
            );
            expected.push(
                json!({"nonce": case.payload["authorization"]["nonce"], "tx": tx, "success": true,
                       "authorizer": case.payload["authorization"]["from"], "root_owner": case.signer.to_string()}),
            );
            assert_eq!(read_entries(&settlements(&dir, chain)), expected);
        }
    }
}

#[tokio::test]
async fn unfinished_gui_signature_is_never_forwarded() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir, TEST_ADDRESS);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/paid", listener.local_addr().unwrap());
    let required = requirement(active_chain(), 2, &url);
    let rx = serve_mock(listener.try_clone().unwrap(), vec![challenge(&required)]);
    let request = FetchRequest::get();
    let (result, ()) = timeout(LIMIT, async {
        tokio::join!(
            run_x402(&url, &request, None, None),
            reply(&dir, TEST_ADDRESS, &url, None)
        )
    })
    .await
    .unwrap();
    let out = result.unwrap().outcome;
    assert_eq!(out.payment_state(), PAYMENT_NONE);
    assert_eq!(out.to_json()["status"], "failed");
    assert!(!out.paid());
    assert!(payment_headers(&rx.recv_timeout(LIMIT).unwrap()).is_empty());
    assert_no_retry(&listener);
    assert!(!settlements(&dir, active_chain()).exists());
}

#[tokio::test]
async fn connect_failure_after_approval_never_sends_the_signature() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    let case = Contract::new(active_chain(), 1, "https://example.com");
    // 첫 응답 뒤 리스너가 닫혀 결제 요청은 연결 단계에서 끝난다.
    let (url, rx) = spawn_mock(vec![challenge(&case.required)]);
    let err = run_approved(&dir, &case, &format!("{url}/paid"), &sample_request())
        .await
        .err()
        .unwrap();
    assert!(err.contains("paid re-request failed"), "{err}");
    assert!(payment_headers(&rx.recv_timeout(LIMIT).unwrap()).is_empty());
    assert!(!settlements(&dir, active_chain()).exists());
}

#[tokio::test]
async fn disconnect_after_signature_never_replays_the_request() {
    let Some(dir) = isolated_home(&[BASE_MAINNET]) else {
        return;
    };
    let request = FetchRequest::build(
        Some("POST"),
        &[],
        Some(&json!({"query": "a".repeat(128 * 1024)})),
    )
    .unwrap();
    for limit in [1, usize::MAX] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/paid", listener.local_addr().unwrap());
        let case = Contract::new(active_chain(), 2, &url);
        let seller = listener.try_clone().unwrap();
        let challenge = challenge(&case.required);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = seller.accept().unwrap();
            let probe = read_request(&mut stream, usize::MAX);
            stream.write_all(challenge.as_bytes()).unwrap();
            drop(stream);
            let (mut stream, _) = seller.accept().unwrap();
            let paid = read_request(&mut stream, limit);
            drop(stream);
            tx.send((probe, paid)).unwrap();
        });
        let out = run_approved(&dir, &case, &url, &request)
            .await
            .unwrap()
            .outcome;
        let (probe, paid) = rx.recv_timeout(LIMIT).unwrap();
        assert!(payment_headers(&probe).is_empty());
        case.verify(paid.header(case.header).unwrap());
        if limit == 1 {
            assert!(!paid.body.is_empty() && paid.body.len() < probe.body.len());
        } else {
            assert_eq!(paid.body, probe.body);
        }
        assert_no_retry(&listener);
        assert_eq!(out.payment_state(), PAYMENT_UNKNOWN);
        let result = out.to_json();
        assert_eq!(result["paid"], true);
        assert_eq!(result["payment"], "unknown");
        assert_eq!(result["status"], "unknown");
        assert!(result["notice"].as_str().unwrap().contains("pay twice"));
        assert!(!settlements(&dir, active_chain()).exists());
    }
}

#[tokio::test]
async fn retired_challenge_stops_before_wallet_approval() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA, BASE_MAINNET]) else {
        return;
    };
    for version in [1, 2] {
        let mut required = requirement(active_chain(), version, "https://example.com");
        required["accepts"] = json!(retired_offers(&required["accepts"][0]));
        wallet_ready(&dir, TEST_ADDRESS);
        let (url, rx) = spawn_mock(vec![challenge(&required)]);
        let result = timeout(LIMIT, run_x402(&url, &FetchRequest::get(), None, None)).await;
        assert!(!dir.join("payment_request.json").exists());
        let err = result.unwrap().err().unwrap();
        assert!(
            err.contains("x402-direct") && err.contains("eip3009-client-broadcast"),
            "{err}"
        );
        assert!(payment_headers(&rx.recv_timeout(LIMIT).unwrap()).is_empty());
    }
}

#[test]
fn response_before_display_and_header_remain_visible_to_later_payments() {
    use crate::fetch::{record_received, MAX_BODY_CHARS};
    use crate::taint::evaluate_payment_taint;
    use reqwest::header::{HeaderMap, CONTENT_TYPE, LOCATION};
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    let url = |s| reqwest::Url::parse(s).unwrap();
    let a = url("https://catalog.example/path?q=secret");
    let b = url("https://seller.example");
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());
    let large = format!(
        "{} https://seller.example/pay",
        " ".repeat(MAX_BODY_CHARS + 1)
    );
    record_received(None, &a, &headers, large.as_bytes(), false).unwrap();
    let check = |hops: &[reqwest::Url], to| {
        evaluate_payment_taint(Some(TEST_ADDRESS), hops, to)
            .tainted_from
            .unwrap()
    };
    assert_eq!(
        check(std::slice::from_ref(&b), ""),
        "https://catalog.example"
    );
    wallet_ready(&dir, TEST_ADDRESS);
    headers.insert(
        "payment-required",
        B64.encode(json!({"accepts":[{"payTo":PAY_TO}]}).to_string())
            .parse()
            .unwrap(),
    );
    record_received(Some(TEST_ADDRESS), &b, &headers, b"{}", false).unwrap();
    assert_eq!(
        check(std::slice::from_ref(&b), PAY_TO),
        "https://catalog.example"
    );
    assert_eq!(check(&[], PAY_TO), "https://seller.example");
    let (id, _, _) = payment::write_request_agent("USDC", PAY_TO, "1", "", None).unwrap();
    let path = dir.join("payment_request.json");
    let request: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(request["id"], id);
    assert_eq!(request["taint_checked"], true);
    assert_eq!(request["tainted_from"], "https://seller.example");
    fs::remove_file(path).unwrap();
    headers.remove("payment-required");
    headers.insert(LOCATION, "//new.example/a".parse().unwrap());
    record_received(Some(TEST_ADDRESS), &a, &headers, b"", false).unwrap();
    assert_eq!(
        check(&[url("https://new.example")], ""),
        "redirect:https://catalog.example"
    );
    headers.remove(LOCATION);
    headers.insert(CONTENT_TYPE, "application/pdf".parse().unwrap());
    record_received(Some(TEST_ADDRESS), &a, &headers, b"%PDF", false).unwrap();
    assert_eq!(check(&[], ""), "partial:https://catalog.example");
    headers.insert(CONTENT_TYPE, "text/plain".parse().unwrap());
    record_received(Some(TEST_ADDRESS), &b, &headers, b"abc", true).unwrap();
    assert_eq!(check(&[], ""), "partial:https://seller.example");
    let encoded = url("https://encoded.example");
    headers.insert(CONTENT_TYPE, "text/plain; charset=utf-7".parse().unwrap());
    record_received(Some(TEST_ADDRESS), &encoded, &headers, b"+ADA-x", false).unwrap();
    assert_eq!(check(&[], ""), "partial:https://encoded.example");
    for file in fs::read_dir(dir.join("taint")).unwrap().flatten() {
        if file.path().extension().unwrap() == "json" {
            let data = fs::read_to_string(file.path()).unwrap();
            assert!(!data.contains("secret") && !data.contains("/pay"));
        }
    }
}

#[test]
fn unsupported_gui_does_not_receive_a_payment_request() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir, TEST_ADDRESS);
    for beat in [
        json!({"ts":payment::now_secs()}),
        json!({"ts":payment::now_secs(),"ui_ok":true,"kinds":["x402","transfer"]}),
        json!({"ts":payment::now_secs(),"capabilities":["other"]}),
    ] {
        fs::write(dir.join("app_alive.json"), beat.to_string()).unwrap();
        assert!(payment::app_alive());
        assert!(payment::write_request_agent("USDC", PAY_TO, "1", "", None).is_err());
        assert!(payment::write_x402_request(
            PAY_TO,
            "1",
            "",
            "https://pay.example",
            None,
            BASE_SEPOLIA.chain_id
        )
        .is_err());
        assert!(!dir.join("payment_request.json").exists());
    }
}

#[test]
fn unshareable_response_is_withheld_without_reversing_payment_state() {
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    fs::write(dir.join(policy::TAINT_DIR_NAME), b"not a directory").unwrap();
    let source = reqwest::Url::parse("https://a.example").unwrap();
    let failure =
        crate::fetch::record_received(None, &source, &Default::default(), PAY_TO.as_bytes(), false)
            .unwrap_err();
    assert!(!failure.contains(PAY_TO));
    for (proof, state) in [
        (
            SettlementEvidence::Verified {
                tx: format!("0x{}", "ab".repeat(32)),
            },
            PAYMENT_CONFIRMED,
        ),
        (SettlementEvidence::Unverified, PAYMENT_UNKNOWN),
    ] {
        let mut out = paid(proof);
        let X402Outcome::Paid {
            notice,
            body,
            settlement,
            ..
        } = &mut out
        else {
            unreachable!()
        };
        *settlement = "external".into();
        (*body, *notice) = super::deliver::paid_content(Err(failure.clone()), settlement);
        let json = out.to_json();
        assert_eq!(json["payment"], state);
        assert_eq!(json["paid"], true);
        assert_eq!(json["body"], "");
        assert_eq!(json["settlement"], "");
        assert!(json["notice"]
            .as_str()
            .unwrap()
            .contains("Do not pay again"));
    }
}

#[tokio::test]
async fn external_mentions_block_initial_private_requests_before_connecting() {
    use crate::taint::{record_redirect_hops, record_response};
    use reqwest::Url;
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    let source = Url::parse("https://catalog.example/list").unwrap();
    let body = b"http://127.0.0.1:8000/a http://[::1]:9000 http://192.168.1.7:8000";
    record_response(None, &source, &[body], false).unwrap();
    wallet_ready(&dir, TEST_ADDRESS);
    let redirect = Url::parse("http://localhost:9001/admin").unwrap();
    record_redirect_hops(Some(TEST_ADDRESS), &[source, redirect.clone()]).unwrap();

    // 다른 포트를 직접 지정하거나 루프백끼리 안내한 요청은 허용한다.
    let direct = Url::parse("http://127.0.0.1:8001/").unwrap();
    let requires_public = || probe::requires_public_destination(Some(TEST_ADDRESS), &direct);
    assert!(!requires_public());
    for local in [
        "http://[::1]:8080",
        "http://127.0.0.2",
        "http://dev.localhost",
    ] {
        record_response(
            Some(TEST_ADDRESS),
            &Url::parse(local).unwrap(),
            &[direct.as_str().as_bytes()],
            false,
        )
        .unwrap();
        assert!(!requires_public());
    }

    for url in [
        "http://127.0.0.1:8000/different-path",
        "http://[::1]:9000/",
        "http://192.168.1.7:8000/",
        redirect.as_str(),
    ] {
        let err = timeout(LIMIT, run_x402(url, &FetchRequest::get(), None, None))
            .await
            .unwrap()
            .err()
            .unwrap();
        assert!(err.contains("public destination"), "{err}");
    }
    assert!(!dir.join("payment_request.json").exists());
}

#[tokio::test]
async fn partial_public_taint_and_degraded_store_block_initial_loopback_requests() {
    use crate::taint::{record_partial, record_response};
    use reqwest::Url;
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir, TEST_ADDRESS);

    // 정상 저장소 + 루프백 partial 만 있을 때는 직접 호출한 로컬 서버 요청을 허용한다.
    let local_partial = Url::parse("http://127.0.0.1:8123/partial").unwrap();
    record_partial(Some(TEST_ADDRESS), &local_partial).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/ok", listener.local_addr().unwrap());
    let rx = serve_mock(listener.try_clone().unwrap(), vec![http("200 OK", "", "{}")]);
    let ok = timeout(LIMIT, run_x402(&url, &FetchRequest::get(), None, None))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ok.outcome,
        X402Outcome::NotPaid {
            http_status: 200,
            ..
        }
    ));
    let _ = rx.recv_timeout(LIMIT).unwrap();

    // origin 파싱 불가 URL은 fail-closed 로 공개 목적지 검증 대상이 된다.
    assert!(probe::requires_public_destination(
        Some(TEST_ADDRESS),
        &Url::parse("ftp://127.0.0.1:8000/file").unwrap()
    ));

    // 공개 출처의 partial(추출 상한 초과 포함)이 있으면 언급되지 않은 루프백 첫 요청도 연결 전에 차단한다.
    let overflow: String = (1..=65)
        .map(|n| format!("https://{n}.site.example/a "))
        .collect();
    let public_source = Url::parse("https://catalog.example/overflow").unwrap();
    record_response(
        Some(TEST_ADDRESS),
        &public_source,
        &[overflow.as_bytes()],
        false,
    )
    .unwrap();
    let blocked_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let blocked_url = format!("http://{}/admin", blocked_listener.local_addr().unwrap());
    let err = timeout(
        LIMIT,
        run_x402(&blocked_url, &FetchRequest::get(), None, None),
    )
    .await
    .unwrap()
    .err()
    .unwrap();
    assert!(err.contains("public destination"), "{err}");
    assert_no_retry(&blocked_listener);

    // 저장소 손상(store_degraded) 상태에서도 루프백 첫 요청을 연결 전에 차단한다.
    let taint_dir = dir.join(policy::TAINT_DIR_NAME);
    for entry in fs::read_dir(&taint_dir).unwrap().flatten() {
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            fs::write(entry.path(), b"{").unwrap();
        }
    }
    let err = timeout(
        LIMIT,
        run_x402(&blocked_url, &FetchRequest::get(), None, None),
    )
    .await
    .unwrap()
    .err()
    .unwrap();
    assert!(err.contains("public destination"), "{err}");
    assert_no_retry(&blocked_listener);

    // 저장소 디렉터리 읽기 실패(store_degraded)에서도 루프백 첫 요청을 차단한다.
    fs::remove_dir_all(&taint_dir).unwrap();
    fs::write(&taint_dir, b"not a directory").unwrap();
    let err = timeout(
        LIMIT,
        run_x402(&blocked_url, &FetchRequest::get(), None, None),
    )
    .await
    .unwrap()
    .err()
    .unwrap();
    assert!(err.contains("public destination"), "{err}");
    assert_no_retry(&blocked_listener);
}

#[test]
fn agent_check_excludes_known_payee_and_payment_origin_without_clearing_other_evidence() {
    use crate::erc8004::{trust_from, AgentRecord};
    use crate::taint::{evaluate_payment_taint, track_agent_check, track_rpc};
    use reqwest::Url;
    let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
        return;
    };
    wallet_ready(&dir, TEST_ADDRESS);
    let rpc = "https://rpc.example";
    let other = "0x3333333333333333333333333333333333333333";
    let record = AgentRecord {
        agent_id: 7,
        chain_id: active_chain().chain_id,
        registered: true,
        owner: other.into(),
        wallet: PAY_TO.to_ascii_lowercase(),
        token_uri: "https://metadata.example/agent".into(),
        uri_domain: "api.example".into(),
        service_domains: vec!["api.example".into(), "other.example".into()],
        declared_name: String::new(),
        feedback_clients: Some(1),
    };
    let check = |hops: &[Url], to| evaluate_payment_taint(Some(TEST_ADDRESS), hops, to);

    // 기본 HTTPS 포트(443 생략·명시 모두) 결제에서 내부 ERC-8004 신원 대조 일치는 오염을 만들지 않는다.
    let api_url = Url::parse("https://api.example/paid").unwrap();
    let checked = track_agent_check(rpc, Ok(record.clone()), PAY_TO, Some(&api_url)).unwrap();
    assert_eq!(checked, record);
    let trust = trust_from(&checked, PAY_TO, api_url.as_str());
    assert_eq!(trust.wallet_check, "match");
    assert_eq!(trust.domain_check, "match");
    payment::write_x402_request(
        PAY_TO,
        "1",
        "",
        api_url.as_str(),
        Some(trust),
        record.chain_id,
    )
    .unwrap();
    let path = dir.join("payment_request.json");
    let req: payment::PaymentRequest =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(req.taint.is_clear());
    fs::remove_file(&path).unwrap();
    assert!(check(&[Url::parse("https://api.example:443/paid").unwrap()], PAY_TO).is_clear());

    // 메타데이터 내 다른 도메인과 다른 주소는 계속 추적한다.
    assert_eq!(check(&[], other), policy::TaintEvidence::tainted(rpc));
    for link in ["https://metadata.example/x", "https://other.example/x"] {
        assert_eq!(
            check(&[Url::parse(link).unwrap()], ""),
            policy::TaintEvidence::tainted(rpc)
        );
    }

    // URL 없는 직접 송금 내부 대조는 수취인만 제외하고 등록 도메인은 기록한다.
    let checked = track_agent_check(rpc, Ok(record.clone()), PAY_TO, None).unwrap();
    let trust = trust_from(&checked, PAY_TO, "");
    assert_eq!(trust.wallet_check, "match");
    payment::write_request_agent("USDC", PAY_TO, "1", "", Some(trust)).unwrap();
    let req: payment::PaymentRequest =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(req.taint.is_clear());
    fs::remove_file(&path).unwrap();
    assert_eq!(
        check(std::slice::from_ref(&api_url), ""),
        policy::TaintEvidence::tainted(rpc)
    );

    // 이전 증거와 단독 lookup_agent(track_rpc) 기록은 이후 내부 대조로 지워지지 않는다.
    track_rpc(rpc, Ok(record.clone())).unwrap();
    track_agent_check(rpc, Ok(record.clone()), PAY_TO, Some(&api_url)).unwrap();
    assert_eq!(check(&[], PAY_TO), policy::TaintEvidence::tainted(rpc));
    assert_eq!(
        check(std::slice::from_ref(&api_url), PAY_TO),
        policy::TaintEvidence::tainted(rpc)
    );

    // HTTP 기본 포트(80)도 동일하게 정규화해 제외하되 RPC 오류 문자열은 제외하지 않는다.
    let http_rpc = "http://rpc.example";
    let http_url = Url::parse("http://clean-http.example:80/paid").unwrap();
    let http_record = AgentRecord {
        uri_domain: "clean-http.example".into(),
        service_domains: vec!["clean-http.example".into()],
        token_uri: String::new(),
        owner: PAY_TO.to_ascii_lowercase(),
        ..record
    };
    let fresh_owner = "0x4444444444444444444444444444444444444444";
    wallet_ready(&dir, fresh_owner);
    // fresh_owner 에는 이전 기록이 없다(단, unattributed 에는 없음을 전제).
    let http_check = |hops: &[Url], to| evaluate_payment_taint(Some(fresh_owner), hops, to);
    track_agent_check(http_rpc, Ok(http_record), PAY_TO, Some(&http_url)).unwrap();
    assert!(http_check(&[Url::parse("http://clean-http.example/paid").unwrap()], PAY_TO).is_clear());
    let _ = track_agent_check(
        http_rpc,
        Err("rpc error http://clean-http.example/paid".into()),
        PAY_TO,
        Some(&http_url),
    );
    assert_eq!(
        http_check(&[Url::parse("http://clean-http.example/paid").unwrap()], PAY_TO),
        policy::TaintEvidence::tainted(http_rpc)
    );
}
