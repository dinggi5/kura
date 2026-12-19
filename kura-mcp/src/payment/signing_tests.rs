// 결제 요청의 프로젝트 각인·에이전트 서명·영수증 서명 키 인계 테스트.

use std::fs;

use alloy::primitives::{hex, Signature};
use serde_json::json;
use std::str::FromStr;

use super::request::request_fields;
use super::*;
use crate::agent::tests::{isolated_home, write_key};

const KEY: &str = "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";

fn recover(sig: &str, req: &PaymentRequest) -> String {
    let msg = kura_shared::request_message(&request_fields(req));
    let addr = Signature::from_str(sig)
        .unwrap()
        .recover_address_from_msg(msg)
        .unwrap();
    format!("0x{}", hex::encode(addr.as_slice()))
}

fn read_request() -> PaymentRequest {
    serde_json::from_slice(&fs::read(request_path().unwrap()).unwrap()).unwrap()
}

fn approved(id: &str, nonce: &str) -> PaymentResult {
    let auth = json!({"from": "a", "to": "b", "value": "1", "validAfter": "0",
        "validBefore": "9", "nonce": nonce});
    PaymentResult {
        id: id.into(),
        status: "approved".into(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: Some(
            serde_json::from_value(json!({"signature": "s", "authorization": auth})).unwrap(),
        ),
    }
}

#[test]
fn project_name_rule_allows_empty_and_rejects_unsafe_names() {
    assert!(check_project("").is_ok());
    assert!(check_project("Weekly report").is_ok());
    assert!(check_project(&"a".repeat(crate::policy::PROJECT_MAX_CHARS)).is_ok());
    for bad in [" lead", "trail ", "line\nbreak", "\u{202e}flip"] {
        assert!(check_project(bad).is_err(), "{bad:?}");
    }
    assert!(check_project(&"a".repeat(crate::policy::PROJECT_MAX_CHARS + 1)).is_err());
}

#[test]
fn handoff_moves_the_signer_from_request_to_nonce_only_on_approval() {
    let nonce = format!("0x{}", "Ab".repeat(32));
    handoff::remember("req-ok", "0xsigner");
    handoff::bind("req-ok", Some(&approved("req-ok", &nonce)));
    assert_eq!(
        handoff::take_signer(&nonce.to_lowercase()).as_deref(),
        Some("0xsigner")
    );
    assert_eq!(handoff::take_signer(&nonce), None, "한 번만 꺼낸다");

    for (id, result) in [
        ("req-no", None),
        ("req-other", Some(approved("someone-else", "0x01"))),
        (
            "req-rejected",
            Some(PaymentResult {
                status: "rejected".into(),
                ..approved("req-rejected", "0x02")
            }),
        ),
    ] {
        handoff::remember(id, "0xsigner");
        handoff::bind(id, result.as_ref());
    }
    for nonce in ["0x01", "0x02"] {
        assert_eq!(handoff::take_signer(nonce), None);
    }

    handoff::note_receipt("0xTX", "beef");
    assert_eq!(take_receipt_sha256("0xtx").as_deref(), Some("beef"));
    assert_eq!(take_receipt_sha256("0xtx"), None);
}

#[cfg(unix)]
#[test]
fn request_carries_project_and_an_agent_signature_over_the_final_fields() {
    let Some(dir) = isolated_home("KURA_PAYMENT_AGENT_HOME", "claude-code") else {
        return;
    };
    use crate::wallet::tests::{signed_wallet_with_seal, SUB};
    let (signed, seal) = signed_wallet_with_seal();
    fs::write(dir.join("wallet.enc"), signed.to_string()).unwrap();
    fs::write(dir.join("seal.json"), seal.to_string()).unwrap();
    fs::write(
        heartbeat_path().unwrap(),
        json!({"ts": now_secs(), "capabilities": [crate::policy::CAPABILITY_TAINT_V1]}).to_string(),
    )
    .unwrap();
    let chain = crate::chain::active_chain().chain_id;
    let hop = reqwest::Url::parse("https://seller.example/data?q=1").unwrap();
    let write = |project: &str| {
        write_x402_request_with_project(
            "0x1111111111111111111111111111111111111111",
            "0.5",
            "memo",
            hop.as_str(),
            None,
            chain,
            std::slice::from_ref(&hop),
            project,
        )
    };

    // 키 없는 연결은 서명 없이 프로젝트만 각인한다.
    let keyless = write("report").unwrap();
    let req = read_request();
    assert_eq!(
        (req.project.as_str(), req.agent_sig.as_ref()),
        ("report", None)
    );
    assert_eq!(keyless.agent_address, None);
    fs::remove_file(request_path().unwrap()).unwrap();

    let address = write_key(&dir, "claude-code", KEY);
    let claimed = write("report").unwrap();
    let mut req = read_request();
    let sig = req.agent_sig.clone().unwrap();
    assert_eq!(
        (sig.id.as_str(), sig.address.as_str()),
        ("claude-code", address.as_str())
    );
    assert_eq!(claimed.agent_address.as_deref(), Some(address.as_str()));
    assert!(req.taint.taint_checked);
    assert_eq!((req.from.as_str(), req.account), (SUB, 2));
    assert_eq!(recover(&sig.sig, &req), address);
    req.taint.tainted_from = Some("https://evil.example".into());
    assert_ne!(
        recover(&sig.sig, &req),
        address,
        "출처 추적 결과도 서명 범위다"
    );
    let nonce = "0x77";
    handoff::bind(&claimed.id, Some(&approved(&claimed.id, nonce)));
    assert_eq!(handoff::take_signer(nonce), Some(address));
    fs::remove_file(request_path().unwrap()).unwrap();

    // 이름 규칙을 어기거나 키가 깨졌으면 요청 파일을 쓰지 않는다.
    assert!(write(" spaced").is_err());
    fs::write(
        crate::policy::agent_key_path(&dir, "claude-code").unwrap(),
        "{",
    )
    .unwrap();
    assert!(write("report").is_err());
    assert!(!request_path().unwrap().exists());
}
