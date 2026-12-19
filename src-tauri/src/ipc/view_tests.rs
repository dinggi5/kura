use super::*;
use crate::agents::{ActiveMandate, Verdict};
use alloy::primitives::U256;

const FROM: &str = "0x2222222222222222222222222222222222222222";
const AGENT_ADDR: &str = "0x3333333333333333333333333333333333333333";
const NOW: u64 = 20_000 * 86_400 + 100;

fn req() -> PaymentRequest {
    serde_json::from_value(serde_json::json!({
        "id": "req-1", "token": "USDC", "to": "0x4444444444444444444444444444444444444444",
        "amount": "0.01", "memo": "", "created": NOW, "kind": "x402",
        "resource": "https://data.example/tide", "chain_id": 8453, "account": 0,
        "from": FROM, "taint_checked": true, "tainted_from": "", "project": "port-report",
    }))
    .unwrap()
}

fn mandate(budget: &str, daily: &str) -> ActiveMandate {
    let mut body = super::super::agent_gate::tests::body(budget, daily, &[], 0);
    body.agent_address = AGENT_ADDR.into();
    ActiveMandate {
        id: body.id.clone(),
        stem: "stem".into(),
        body,
        stale: false,
    }
}

fn env() -> (Clock, u64, &'static str, u8) {
    (
        Clock {
            today: NOW / 86_400,
            now: NOW,
        },
        600,
        "boot:1",
        6,
    )
}

#[test]
fn mandate_left_takes_the_smaller_remaining() {
    let mut o = OwnerAgentSpend::default();
    o.mandates
        .entry("stem".into())
        .or_default()
        .reserve("r", U256::from(300_000u64), NOW / 86_400, NOW)
        .unwrap();
    let today = NOW / 86_400;
    assert_eq!(
        mandate_left(&mandate("1000000", "0"), &o, today).unwrap(),
        U256::from(700_000u64)
    );
    assert_eq!(
        mandate_left(&mandate("1000000", "500000"), &o, today).unwrap(),
        U256::from(200_000u64)
    );
    let mut stale = mandate("1000000", "0");
    stale.stale = true;
    assert_eq!(mandate_left(&stale, &o, today).unwrap(), U256::ZERO);
}

#[test]
fn request_view_reports_verdict_project_and_budget() {
    let r = req();
    let registered = Verdict::Registered {
        id: "claude-code".into(),
        address: AGENT_ADDR.into(),
    };
    let mut o = OwnerAgentSpend::default();
    let v = request_view(&r, &registered, None, &o, env());
    assert_eq!(
        (v.verdict.as_str(), v.agent.as_str(), v.project_open),
        ("registered", "claude-code", false)
    );
    assert_eq!(v.mandate_left, None);
    let facts = crate::project::Facts {
        agent: "claude-code",
        agent_address: AGENT_ADDR,
        project: "port-report",
        kind: "x402",
        token: "USDC",
        chain_id: 8453,
        from: FROM,
        seller: "https://data.example",
        taint_clean: true,
        amount: U256::from(10_000u64),
    };
    crate::project::open_or_raise(
        &mut o,
        &facts,
        U256::from(1_000_000u64),
        "r0",
        env().0,
        "boot:1",
    )
    .unwrap();
    let m = mandate("2000000", "0");
    let v = request_view(&r, &registered, Some(&m), &o, env());
    assert!(v.project_open);
    assert_eq!(v.project_left.as_deref(), Some("0.99"));
    assert_eq!(v.mandate_left.as_deref(), Some("2"));
    let mut closed_env = env();
    closed_env.2 = "boot:2";
    assert!(!request_view(&r, &registered, None, &o, closed_env).project_open);
    for (verdict, name) in [
        (Verdict::Keyless, "keyless"),
        (Verdict::BadSig, "bad"),
        (Verdict::Unregistered { id: "codex".into() }, "unregistered"),
    ] {
        let v = request_view(&r, &verdict, None, &o, env());
        assert_eq!(v.verdict, name);
        assert!(!v.project_open);
    }
}
