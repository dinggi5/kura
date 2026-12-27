use super::*;
use crate::policy::RECEIPT_KIND;
use alloy::primitives::B256;
use alloy::signers::{local::PrivateKeySigner, SignerSync};

const CHAIN: u64 = 8453;

fn signer(b: u8) -> PrivateKeySigner {
    PrivateKeySigner::from_bytes(&B256::repeat_byte(b)).unwrap()
}

fn addr(s: &PrivateKeySigner) -> String {
    s.address().to_string().to_ascii_lowercase()
}

fn entry() -> HistoryEntry {
    HistoryEntry {
        token: "USDC".into(),
        to: "0x4444444444444444444444444444444444444444".into(),
        amount: "0.01".into(),
        status: "settled".into(),
        detail: "0xnonce".into(),
        agent: "codex".into(),
        project: "port-report".into(),
        ..Default::default()
    }
}

fn body() -> ReceiptBody {
    ReceiptBody {
        v: 1,
        kind: RECEIPT_KIND.into(),
        chain_id: CHAIN,
        nonce: "0xNONCE".into(),
        settle_tx: "0xtx".into(),
        pay_to: "0x4444444444444444444444444444444444444444".into(),
        amount: "0.01".into(),
        method: "GET".into(),
        url: "https://data.example/tide".into(),
        received_at: 1,
        sha256: "a".repeat(64),
        bytes: 10,
        content_type: "application/json".into(),
        project: "port-report".into(),
        agent: "codex".into(),
    }
}

fn note(s: &PrivateKeySigner, body: &ReceiptBody) -> SignedNote {
    let message = serde_json::to_string(body).unwrap();
    let sig = s
        .sign_message_sync(&receipt_signing_bytes(&message))
        .unwrap();
    SignedNote {
        message,
        signer: addr(s),
        sig: hex::encode_prefixed(sig.as_bytes()),
    }
}

#[test]
fn receipt_from_registered_key_is_accepted() {
    let key = signer(7);
    let n = note(&key, &body());
    assert!(verify(&entry(), &n, &[addr(&key)], CHAIN));
    assert!(verify(
        &entry(),
        &n,
        &["0x0".into(), addr(&key).to_uppercase().replace("0X", "0x")],
        CHAIN
    ));
}

#[test]
fn receipt_mismatches_are_rejected() {
    let key = signer(7);
    let expected = [addr(&key)];
    let changes: Vec<fn(&mut ReceiptBody)> = vec![
        |b| b.nonce = "0xother".into(),
        |b| b.pay_to = "0x5555555555555555555555555555555555555555".into(),
        |b| b.amount = "0.010".into(),
        |b| b.chain_id = 84532,
        |b| b.agent = "claude-code".into(),
        |b| b.project = String::new(),
        |b| b.kind = "kura.mandate".into(),
        |b| b.sha256 = "zz".into(),
    ];
    for change in changes {
        let mut b = body();
        change(&mut b);
        assert!(
            !verify(&entry(), &note(&key, &b), &expected, CHAIN),
            "{b:?}"
        );
    }
    let n = note(&key, &body());
    assert!(
        !verify(&entry(), &n, &[addr(&signer(8))], CHAIN),
        "등록되지 않은 키"
    );
    let mut wrong_signer = n.clone();
    wrong_signer.signer = addr(&signer(8));
    assert!(!verify(&entry(), &wrong_signer, &expected, CHAIN));
    let mut tampered = n.clone();
    tampered.message = tampered.message.replace("tide", "wave");
    assert!(!verify(&entry(), &tampered, &expected, CHAIN));
    let mut no_agent = entry();
    no_agent.agent.clear();
    assert!(!verify(&no_agent, &n, &expected, CHAIN));
    let mut bad_sig = n;
    bad_sig.sig = "0x00".into();
    assert!(!verify(&entry(), &bad_sig, &expected, CHAIN));
}

#[test]
fn unverifiable_receipt_is_dropped_on_settlement() {
    // 등록부가 비어 있으면(키를 확인할 수 없으면) 영수증을 붙이지 않는다.
    let _dir = crate::store::test_dir::use_temp("receipt-drop");
    let key = signer(7);
    let mut e = entry();
    attach(&mut e, Some(&note(&key, &body())));
    assert!(e.receipt.is_none());
    attach(&mut e, None);
    assert!(e.receipt.is_none());
}
