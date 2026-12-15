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
        let dir = policy::jigap_dir_in(Path::new(&home));
        assert_eq!(wallet::jigap_dir().unwrap(), dir);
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
            .env("KURA_LANG", "en")
            .env("KURA_CHAIN_ID", chain.chain_id.to_string())
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .output()
            .unwrap();
        let ran = policy::jigap_dir_in(&home).exists();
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
        json!({"ts": payment::now_secs()}).to_string(),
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
