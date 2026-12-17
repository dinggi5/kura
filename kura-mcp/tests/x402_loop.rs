// x402 HTTP 결제 루프 통합 테스트(V1·V2).
// 로컬 목 서버를 띄워 GET → 402 파싱 → EIP-3009 서명 → 결제 헤더 재요청 → 서명자 복구 → 200 전체 흐름을 검증한다.

use alloy::primitives::{address, Address, B256, U256};
use alloy::signers::local::PrivateKeySigner;
use alloy::sol;
use alloy::sol_types::{eip712_domain, SolStruct};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::str::FromStr;

// Base Sepolia USDC EIP-712 도메인 상수(src-tauri와 동일).
const USDC_ADDRESS: Address = address!("0x036CbD53842c5426634e7929541eC2318f3dCF7e");
const CHAIN_ID: u64 = 84_532;
const USDC_NAME: &str = "USDC";
const USDC_VERSION: &str = "2";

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

const PAY_TO: &str = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";
const MAX_AMOUNT: &str = "10000"; // 0.01 USDC (base units)
const PAID_BODY: &str = "{\"secret\":\"프리미엄 데이터 42\"}";

/// 목 서버가 에뮬레이션할 x402 프로토콜 버전.
#[derive(Clone, Copy)]
enum Mode {
    V1, // 본문 JSON, base-sepolia, X-PAYMENT
    V2, // payment-required 헤더(base64), eip155:84532, PAYMENT-SIGNATURE
}

/// 로컬 목 x402 서버를 띄우고 `(URL, 서명자 복구 결과 채널)`을 반환한다.
fn spawn_mock(
    mode: Mode,
    paid_status: u16,
    receipt: String,
) -> (String, std::sync::mpsc::Receiver<Result<Address, String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/data");
    let (tx, rx) = std::sync::mpsc::channel();
    let asset = format!("{USDC_ADDRESS:?}");
    let res_url = url.clone();

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = match stream {
                Ok(s) => s,
                Err(_) => break,
            };
            let req = read_http_request(&mut s);
            // 제출 헤더 확인(V2: payment-signature, V1: x-payment).
            let submit = header_value(&req, "payment-signature")
                .map(|h| (h, true))
                .or_else(|| header_value(&req, "x-payment").map(|h| (h, false)));

            match submit {
                // 첫 요청: 결제 헤더 없음 → 402 응답.
                None => match mode {
                    Mode::V1 => {
                        let body = format!(
                            r#"{{"x402Version":1,"accepts":[{{"scheme":"exact","network":"base-sepolia","maxAmountRequired":"{MAX_AMOUNT}","resource":"{res_url}","description":"테스트 데이터","payTo":"{PAY_TO}","asset":"{asset}","maxTimeoutSeconds":60,"extra":{{"name":"USDC","version":"2"}}}}]}}"#
                        );
                        write_402(&mut s, &body, None);
                    }
                    Mode::V2 => {
                        // V2: payment-required 헤더(base64)에 solana와 EVM 옵션을 함께 제시.
                        let pr = format!(
                            r#"{{"x402Version":2,"error":"Payment required","resource":{{"url":"{res_url}","description":"테스트 데이터 V2","mimeType":""}},"accepts":[{{"scheme":"exact","network":"solana:EtWTRABZaYq6iMfeYKouRu166VU2xqa1","amount":"{MAX_AMOUNT}","asset":"4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU","payTo":"CKsol","maxTimeoutSeconds":300}},{{"scheme":"exact","network":"eip155:84532","amount":"{MAX_AMOUNT}","asset":"{asset}","payTo":"{PAY_TO}","maxTimeoutSeconds":300,"extra":{{"name":"USDC","version":"2"}}}}]}}"#
                        );
                        write_402(&mut s, "{}", Some(&B64.encode(pr)));
                    }
                },
                // 재요청: 결제 헤더 검증 후 200 또는 402 응답.
                Some((header, is_v2)) => match verify_payment(&header) {
                    Ok(signer) => {
                        let settle_hdr = if is_v2 {
                            "PAYMENT-RESPONSE"
                        } else {
                            "X-PAYMENT-RESPONSE"
                        };
                        let reason = match paid_status {
                            200 => "OK",
                            402 => "Payment Required",
                            _ => unreachable!(),
                        };
                        write_response(
                            &mut s,
                            paid_status,
                            reason,
                            PAID_BODY,
                            settle_hdr,
                            &receipt,
                        );
                        let _ = tx.send(Ok(signer));
                        break;
                    }
                    Err(e) => {
                        write_response(
                            &mut s,
                            402,
                            "Payment Required",
                            "{\"error\":\"invalid\"}",
                            "",
                            "",
                        );
                        let _ = tx.send(Err(e));
                        break;
                    }
                },
            }
        }
    });

    (url, rx)
}

/// HTTP 요청 헤더 끝(\r\n\r\n)까지 읽는다.
fn read_http_request(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

/// 대소문자를 무시하고 HTTP 헤더 값을 조회한다.
fn header_value(req: &str, name: &str) -> Option<String> {
    req.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim().eq_ignore_ascii_case(name)).then(|| v.trim().to_string())
    })
}

/// 402 응답을 전송한다(`pr_header`가 있으면 V2 `payment-required` 헤더 포함).
fn write_402(s: &mut TcpStream, body: &str, pr_header: Option<&str>) {
    let extra = pr_header
        .map(|h| format!("payment-required: {h}\r\n"))
        .unwrap_or_default();
    let resp = format!(
        "HTTP/1.1 402 Payment Required\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(resp.as_bytes());
    let _ = s.flush();
}

/// 일반 HTTP 응답을 전송한다(정산 증빙 헤더가 있으면 포함).
fn write_response(
    s: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &str,
    settle_hdr: &str,
    settle: &str,
) {
    let extra = if settle.is_empty() || settle_hdr.is_empty() {
        String::new()
    } else {
        format!("{settle_hdr}: {settle}\r\n")
    };
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(resp.as_bytes());
    let _ = s.flush();
}

/// 결제 헤더(base64 JSON)에서 V1/V2 조건과 EIP-3009 서명자를 검증한다.
fn verify_payment(header: &str) -> Result<Address, String> {
    let raw = B64
        .decode(header.trim())
        .map_err(|e| format!("base64: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| format!("json: {e}"))?;

    // V2는 `accepted` 내부, V1은 최상위에서 scheme·network를 읽는다.
    let (scheme, net) = if v.get("accepted").is_some() {
        (
            v["accepted"]["scheme"].as_str(),
            v["accepted"]["network"].as_str(),
        )
    } else {
        (v["scheme"].as_str(), v["network"].as_str())
    };
    if scheme != Some("exact") {
        return Err("scheme 불일치".into());
    }
    let net = net.unwrap_or_default();
    if net != "base-sepolia" && net != "eip155:84532" {
        return Err(format!("network 불일치: {net}"));
    }

    let auth = &v["payload"]["authorization"];
    let sig_hex = v["payload"]["signature"].as_str().ok_or("서명 없음")?;

    let from =
        Address::from_str(auth["from"].as_str().ok_or("from 없음")?).map_err(|e| e.to_string())?;
    let to = Address::from_str(auth["to"].as_str().ok_or("to 없음")?).map_err(|e| e.to_string())?;
    let value =
        U256::from_str(auth["value"].as_str().ok_or("value 없음")?).map_err(|e| e.to_string())?;
    let valid_after = U256::from_str(auth["validAfter"].as_str().ok_or("validAfter 없음")?)
        .map_err(|e| e.to_string())?;
    let valid_before = U256::from_str(auth["validBefore"].as_str().ok_or("validBefore 없음")?)
        .map_err(|e| e.to_string())?;
    let nonce =
        B256::from_str(auth["nonce"].as_str().ok_or("nonce 없음")?).map_err(|e| e.to_string())?;

    // 요청한 금액·수취인 일치 확인.
    if value != U256::from_str(MAX_AMOUNT).unwrap() {
        return Err("금액 불일치".into());
    }
    if to != Address::from_str(PAY_TO).unwrap() {
        return Err("수취인 불일치".into());
    }

    let domain = eip712_domain! {
        name: USDC_NAME,
        version: USDC_VERSION,
        chain_id: CHAIN_ID,
        verifying_contract: USDC_ADDRESS,
    };
    let order = TransferWithAuthorization {
        from,
        to,
        value,
        validAfter: valid_after,
        validBefore: valid_before,
        nonce,
    };
    let hash = order.eip712_signing_hash(&domain);
    let sig = alloy::primitives::Signature::from_str(sig_hex).map_err(|e| e.to_string())?;
    let recovered = sig
        .recover_address_from_prehash(&hash)
        .map_err(|e| e.to_string())?;
    if recovered != from {
        return Err("서명자 ≠ from (위조)".into());
    }
    Ok(recovered)
}

/// 선택한 요구에 대해 EIP-3009 인가를 서명한다.
fn sign_for(signer: &PrivateKeySigner, pay_to: &str, amount: &str) -> kura_mcp::x402::X402Payment {
    use alloy::signers::SignerSync;
    let to = Address::from_str(pay_to).unwrap();
    let value = U256::from_str(amount).unwrap();
    let valid_before = U256::from(2_000_000_000u64);
    let nonce = B256::from(U256::from(12345u64));

    let domain = eip712_domain! {
        name: USDC_NAME,
        version: USDC_VERSION,
        chain_id: CHAIN_ID,
        verifying_contract: USDC_ADDRESS,
    };
    let order = TransferWithAuthorization {
        from: signer.address(),
        to,
        value,
        validAfter: U256::ZERO,
        validBefore: valid_before,
        nonce,
    };
    let hash = order.eip712_signing_hash(&domain);
    let sig = signer.sign_hash_sync(&hash).unwrap();
    let mut sig_bytes = [0u8; 65];
    sig_bytes[..32].copy_from_slice(&sig.r().to_be_bytes::<32>());
    sig_bytes[32..64].copy_from_slice(&sig.s().to_be_bytes::<32>());
    sig_bytes[64] = 27 + sig.v() as u8;

    kura_mcp::x402::X402Payment {
        signature: format!("0x{}", alloy::hex::encode(sig_bytes)),
        authorization: kura_mcp::x402::X402Authorization {
            from: signer.address().to_string(),
            to: pay_to.into(),
            value: amount.into(),
            valid_after: "0".to_string(),
            valid_before: valid_before.to_string(),
            nonce: nonce.to_string(),
        },
    }
}

/// 지정 모드로 x402 전체 루프를 실행하고 서버가 복구한 서명자 주소를 반환한다.
async fn drive_loop(mode: Mode) -> Address {
    use kura_mcp::x402;
    // 로컬 settings.json과 무관하게 목 서버 기준 체인(Base Sepolia)으로 고정한다.
    std::env::set_var("KURA_CHAIN_ID", "84532");
    let tx = format!("0x{}", "ab".repeat(32));
    let receipt = serde_json::json!({
        "success": true, "transaction": tx, "network": format!("eip155:{CHAIN_ID}"), "amount": MAX_AMOUNT
    });
    let (url, rx) = spawn_mock(mode, 200, B64.encode(receipt.to_string()));
    let client = reqwest::Client::new();

    // 1) 첫 GET → 402 파싱.
    let resp = client.get(&url).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 402, "결제 전엔 402여야 한다");
    let pr_header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let body = resp.text().await.unwrap();
    let required = x402::parse_required(pr_header.as_deref(), &body).expect("결제 요구 파싱");

    // 2) 처리 가능한 USDC 요구 선택.
    let req = x402::pick_requirement(&required).expect("USDC 요구를 골라야 한다");
    assert_eq!(req.amount, MAX_AMOUNT);

    // 3) EIP-3009 서명 및 제출 헤더 조립.
    let signer: PrivateKeySigner =
        "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"
            .parse()
            .unwrap();
    let payment = sign_for(&signer, &req.pay_to, &req.amount);
    let sub = required.build_submission(&req, &payment).unwrap();

    // 4) 결제 헤더 재요청 및 200 응답 확인.
    let paid = client
        .get(&url)
        .header(sub.header_name, &sub.value)
        .send()
        .await
        .unwrap();
    assert_eq!(paid.status().as_u16(), 200, "서명 검증 후 200이어야 한다");
    let raw = paid.headers()[sub.response_header].to_str().unwrap();
    let expect = x402::SettlementExpect::new(required.version, CHAIN_ID, &payment.authorization);
    assert_eq!(
        x402::classify_settlement(paid.status().is_success(), raw, &expect),
        x402::SettlementEvidence::Verified { tx }
    );
    let content = paid.text().await.unwrap();
    assert_eq!(content, PAID_BODY);

    // 5) 서버가 복구한 서명자 주소 검증.
    let recovered = rx.recv().unwrap().expect("서명 검증 통과");
    assert_eq!(recovered, signer.address());
    recovered
}

/// V1(본문 기반, X-PAYMENT) 전체 루프를 검증한다.
#[tokio::test]
async fn x402_loop_v1_signs_and_settles() {
    drive_loop(Mode::V1).await;
}

/// V2(`payment-required` 헤더, `PAYMENT-SIGNATURE`) 전체 루프를 검증한다.
#[tokio::test]
async fn x402_loop_v2_signs_and_settles() {
    drive_loop(Mode::V2).await;
}

#[cfg(unix)]
#[test]
fn x402_loop_cli_distinguishes_unverified_and_pending_responses() {
    use kura_mcp::{payment, policy};
    use serde_json::{json, Value};
    use std::fs;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let tx = format!("0x{}", "ab".repeat(32));
    let pending = B64.encode(
        json!({
            "success": false, "errorReason": "settlement_pending",
            "network": format!("eip155:{CHAIN_ID}"), "transaction": tx, "amount": MAX_AMOUNT
        })
        .to_string(),
    );
    let unverified = B64.encode(r#"{"settled":true,"network":"eip155:84532"}"#);
    for (mode, http_status, receipt, status, exit_code) in [
        (Mode::V1, 200, "", "settlement_unverified", 0),
        (
            Mode::V2,
            200,
            unverified.as_str(),
            "settlement_unverified",
            0,
        ),
        (Mode::V2, 200, pending.as_str(), "settlement_pending", 0),
        (Mode::V2, 402, pending.as_str(), "settlement_pending", 1),
    ] {
        let (url, rx) = spawn_mock(mode, http_status, receipt.into());
        let signer = PrivateKeySigner::random();
        let signed = sign_for(&signer, PAY_TO, MAX_AMOUNT);
        // 실제 지갑과 분리한 홈에서 승인 결과를 모의한다.
        let home = std::env::temp_dir().join(format!("kura-cli-{}", payment::new_id()));
        let dir = policy::jigap_dir_in(&home);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("wallet.enc"),
            json!({"address": signer.address().to_string()}).to_string(),
        )
        .unwrap();
        fs::write(
            dir.join("app_alive.json"),
            json!({"ts": payment::now_secs(), "capabilities": [policy::CAPABILITY_TAINT_V1]})
                .to_string(),
        )
        .unwrap();
        let mut cli = Command::new(env!("CARGO_BIN_EXE_kura"))
            .args(["fetch", &url, "--json"])
            .env("HOME", &home)
            .env("KURA_CHAIN_ID", CHAIN_ID.to_string())
            .env("KURA_LANG", "en")
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let path = dir.join("payment_request.json");
        let deadline = Instant::now() + Duration::from_secs(10);
        while cli.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                cli.kill().unwrap();
                break;
            }
            if path.exists() {
                let req: payment::PaymentRequest =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                let result = json!({"id": req.id, "status": "approved", "tx_hash": "", "detail": "", "x402": signed});
                fs::remove_file(&path).unwrap();
                fs::write(dir.join("result.tmp"), result.to_string()).unwrap();
                fs::rename(dir.join("result.tmp"), dir.join("payment_result.json")).unwrap();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let output = cli.wait_with_output().unwrap();
        let recorded = dir
            .join(policy::chain_file_name(CHAIN_ID, "x402_settlements"))
            .exists();
        fs::remove_dir_all(home).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(exit_code), "{stderr}");
        assert!(stderr.contains("Do not pay again"), "{stderr}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["status"], status);
        assert_eq!(result["http_status"], http_status);
        assert_eq!(result["payment"], "unknown");
        assert_eq!(result["paid"], true);
        assert_eq!(result["body"], PAID_BODY);
        assert_eq!(result["content_type"], "application/json");
        assert_eq!(result["settlement"], receipt);
        if status == "settlement_pending" {
            assert!(
                stderr.contains(&tx) && stderr.contains("Never retry automatically"),
                "{stderr}"
            );
            assert_eq!(result["settlement_tx"], tx);
            assert_eq!(
                result["settlement_explorer"],
                format!("https://sepolia.basescan.org/tx/{tx}")
            );
        } else {
            assert_eq!(result["settlement_tx"], "");
            assert_eq!(result["settlement_explorer"], "");
        }
        assert!(!recorded);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap(),
            signer.address()
        );
    }
}

/// 라이브 x402 V2 엔드포인트의 402 응답 파싱을 검증한다(네트워크 필요, 기본 ignored).
/// 실행: `cargo test --test x402_loop live_real_endpoint_v2_parse -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_real_endpoint_v2_parse() {
    use kura_mcp::x402;
    std::env::set_var("KURA_CHAIN_ID", "84532"); // Base Sepolia 체인 고정
    let url = "https://www.x402.org/protected";
    let client = reqwest::Client::new();
    let resp = client.get(url).send().await.expect("실 엔드포인트 GET");
    assert_eq!(resp.status().as_u16(), 402, "유료 리소스는 402여야 한다");

    let h = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    assert!(
        h.is_some(),
        "실 엔드포인트는 payment-required 헤더로 요구를 준다(V2)"
    );

    let body = resp.text().await.unwrap();
    let required = x402::parse_required(h.as_deref(), &body).expect("V2 헤더 파싱");
    assert_eq!(required.version, 2, "x402Version=2");

    let req = x402::pick_requirement(&required).expect("eip155:84532 USDC 요구 선택");
    assert_eq!(req.network, "eip155:84532");
    let amount = x402::base_units_to_usdc(&req.amount).unwrap();
    println!(
        "LIVE V2 ✓  amount={amount} USDC  payTo={}  resource={url}",
        req.pay_to
    );
}
