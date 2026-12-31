// 조달 영수증 조건(본문 해시·URL 정리·정산 성공)과 정산 기록 부착 테스트.

use super::receipt::{content_digest, receipt_body, receipt_url, ReceiptInput};
use super::{deliver, Delivery};
use crate::fetch::{FetchRequest, FetchedBody, InlineImage};
use crate::payment::{self, SettlementRecord};
use crate::x402;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::str::FromStr;

const KEY: &str = "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";
const PAYER: &str = "0x1111111111111111111111111111111111111111";

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn text_body(text: &str) -> FetchedBody {
    FetchedBody {
        text: text.into(),
        content_type: "application/json".into(),
        bytes: text.len(),
        ..FetchedBody::default()
    }
}

#[test]
fn digest_only_when_the_original_bytes_are_known_in_full() {
    let json = r#"{"wave":"1.2m","label":"한글"}"#;
    assert_eq!(
        content_digest(&text_body(json)),
        Some((sha(json.as_bytes()), json.len() as u64))
    );
    assert_eq!(content_digest(&text_body("")), Some((sha(b""), 0)));
    let image = FetchedBody {
        text: "(saved)".into(),
        content_type: "image/png".into(),
        bytes: 3,
        saved_file: "/tmp/x.png".into(),
        image: Some(InlineImage {
            mime: "image/png".into(),
            data: vec![1, 2, 3],
        }),
        ..FetchedBody::default()
    };
    assert_eq!(content_digest(&image), Some((sha(&[1, 2, 3]), 3)));

    let mut cases = Vec::new();
    for edit in [
        (|b: &mut FetchedBody| b.incomplete = true) as fn(&mut FetchedBody),
        |b| b.save_failed = true,
        |b| b.saved_file = "/tmp/full.json".into(),
        |b| b.saving_file = "/tmp/later.json".into(),
        |b| b.bytes += 1,
        |b| b.text.push(char::REPLACEMENT_CHARACTER),
    ] {
        let mut body = text_body(json);
        edit(&mut body);
        cases.push(body);
    }
    let mut cut_image = image.clone();
    cut_image.bytes = 4;
    cases.push(cut_image);
    for body in cases {
        assert_eq!(content_digest(&body), None, "{body:?}");
    }
}

#[test]
fn receipt_url_drops_query_fragment_and_credentials() {
    assert_eq!(
        receipt_url("https://user:pw@seller.example:8443/v1/data?key=secret#frag"),
        "https://seller.example:8443/v1/data"
    );
    assert_eq!(receipt_url("not a url"), "");
}

fn record(success: bool) -> SettlementRecord {
    SettlementRecord {
        chain_id: 84532,
        nonce: "0x77".into(),
        tx: format!("0x{}", "ab".repeat(32)),
        success,
        authorizer: Some(PAYER.into()),
        root_owner: None,
    }
}

#[test]
fn receipt_body_needs_success_and_a_digest() {
    let ok = record(true);
    let input = |record, digest| ReceiptInput {
        record,
        pay_to: "0xpay",
        amount: "0.01",
        method: "POST",
        resource: "https://seller.example/x?token=1",
        project: "report",
        content_type: "application/json",
        digest,
    };
    let body = receipt_body(&input(&ok, Some(("ff".into(), 2))), "codex", 9).unwrap();
    assert_eq!(
        (
            body.nonce.as_str(),
            body.settle_tx.as_str(),
            body.url.as_str()
        ),
        ("0x77", ok.tx.as_str(), "https://seller.example/x")
    );
    assert_eq!(
        (body.sha256.as_str(), body.bytes, body.received_at),
        ("ff", 2, 9)
    );
    assert_eq!(
        (body.project.as_str(), body.agent.as_str()),
        ("report", "codex")
    );
    assert!(receipt_body(&input(&ok, None), "codex", 9).is_none());
    assert!(receipt_body(&input(&record(false), Some(("ff".into(), 2))), "codex", 9).is_none());
}

/// 응답 하나를 돌려주는 목 서버.
fn serve_once(answer: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/data?key=secret", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let mut seen = Vec::new();
        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
        let _ = s.write_all(answer.as_bytes());
    });
    url
}

fn settlement_header(success: bool, tx: &str) -> String {
    B64.encode(
        json!({"success": success, "transaction": tx, "network": "eip155:84532"}).to_string(),
    )
}

async fn pay(url: &str, nonce: &str) {
    let opts = crate::flow::X402Options {
        project: "report".into(),
        fresh: false,
        ..Default::default()
    };
    deliver(Delivery {
        dir: None,
        sub: x402::Submission {
            header_name: "PAYMENT-SIGNATURE",
            value: "c2lnbmVk".into(),
            response_header: "PAYMENT-RESPONSE",
        },
        url,
        request: &FetchRequest::get(),
        payment_nonce: Some(nonce),
        expect: x402::SettlementExpect {
            protocol_version: 2,
            chain_id: 84532,
            payer: PAYER,
            amount: "10000",
        },
        root_owner: None,
        explorer_prefix: "https://x/tx/",
        amount: "0.01".into(),
        pay_to: "0xpay".into(),
        resource: url.into(),
        opts: &opts,
    })
    .await
    .unwrap();
}

fn answer(header: &str, declared_len: usize, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {declared_len}\r\nPAYMENT-RESPONSE: {header}\r\nConnection: close\r\n\r\n{body}"
    )
}

fn entries(dir: &std::path::Path) -> Vec<Value> {
    let path = dir.join(crate::policy::chain_file_name(84532, "x402_settlements"));
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn settled_full_response_gets_a_receipt_signed_by_the_request_key() {
    let Some(dir) = crate::agent::tests::isolated_home("KURA_RECEIPT_TEST_HOME", "codex") else {
        return;
    };
    let address = crate::agent::tests::write_key(&dir, "codex", KEY);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let tx = format!("0x{}", "ab".repeat(32));
    let content = r#"{"tide":"high 09:12"}"#;

    // 성공 정산 + 끝까지 받은 본문 → 영수증이 붙은 기록 한 건.
    let ok = settlement_header(true, &tx);
    let url = serve_once(answer(&ok, content.len(), content));
    payment::remember_nonce("0xN1", &address);
    rt.block_on(pay(&url, "0xN1"));
    let list = entries(&dir);
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0]["nonce"].as_str(), list[0]["success"].as_bool()),
        (Some("0xN1"), Some(true))
    );
    let note: kura_shared::SignedNote = serde_json::from_value(list[0]["receipt"].clone()).unwrap();
    assert_eq!(note.signer, address);
    let recovered = alloy::primitives::Signature::from_str(&note.sig)
        .unwrap()
        .recover_address_from_msg(kura_shared::receipt_signing_bytes(&note.message))
        .unwrap();
    assert_eq!(format!("{recovered:#x}"), address);
    let body: kura_shared::ReceiptBody = serde_json::from_str(&note.message).unwrap();
    assert_eq!(body.sha256, sha(content.as_bytes()));
    assert_eq!(
        (body.bytes, body.agent.as_str(), body.project.as_str()),
        (content.len() as u64, "codex", "report")
    );
    assert_eq!(
        (body.nonce.as_str(), body.settle_tx.as_str()),
        ("0xN1", tx.as_str())
    );
    assert!(!body.url.contains("secret") && body.url.ends_with("/data"));
    assert_eq!(payment::take_receipt_sha256(&tx), Some(body.sha256.clone()));

    // 본문이 끊기면 정산 기록은 남기되 영수증은 없다.
    let tx2 = format!("0x{}", "cd".repeat(32));
    let ok2 = settlement_header(true, &tx2);
    let url = serve_once(answer(&ok2, content.len() + 50, content));
    payment::remember_nonce("0xN2", &address);
    rt.block_on(pay(&url, "0xN2"));
    // 정산 실패 보고는 바로 기록하고 영수증을 만들지 않는다.
    let bad = settlement_header(false, &tx2);
    let url = serve_once(answer(&bad, content.len(), content));
    payment::remember_nonce("0xN3", &address);
    rt.block_on(pay(&url, "0xN3"));
    // 서명 키를 모르는 결제(키 없는 연결)도 영수증이 없다.
    let tx4 = format!("0x{}", "ef".repeat(32));
    let ok4 = settlement_header(true, &tx4);
    let url = serve_once(answer(&ok4, content.len(), content));
    rt.block_on(pay(&url, "0xN4"));
    // 도중에 키가 바뀌면 영수증을 서명하지 않는다.
    let tx5 = format!("0x{}", "12".repeat(32));
    let ok5 = settlement_header(true, &tx5);
    let url = serve_once(answer(&ok5, content.len(), content));
    payment::remember_nonce("0xN5", "0x000000000000000000000000000000000000dead");
    rt.block_on(pay(&url, "0xN5"));

    let list = entries(&dir);
    let by = |n: &str| list.iter().find(|e| e["nonce"] == n).cloned().unwrap();
    for (nonce, success) in [
        ("0xN2", true),
        ("0xN3", false),
        ("0xN4", true),
        ("0xN5", true),
    ] {
        let e = by(nonce);
        assert_eq!(e["success"].as_bool(), Some(success), "{nonce}");
        assert!(e.get("receipt").is_none(), "{nonce}: {e}");
    }
    for t in [&tx2, &tx4, &tx5] {
        assert_eq!(payment::take_receipt_sha256(t), None);
    }
}
