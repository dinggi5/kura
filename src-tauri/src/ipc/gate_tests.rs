use super::*;
use crate::agent_spend::{Clock, OwnerAgentSpend};
use crate::agents::{ActiveMandate, Verdict};
use crate::policy::{MandateBody, WalletOwner, MANDATE_KIND};
use alloy::primitives::U256;

const OWNER: &str = "0x1111111111111111111111111111111111111111";
const FROM: &str = "0x2222222222222222222222222222222222222222";
const AGENT_ADDR: &str = "0x3333333333333333333333333333333333333333";
const SELLER: &str = "https://data.example";
const NOW: u64 = 20_000 * 86_400 + 100;
const SESSION: &str = "boot:1";
const AUTO: Mode = Mode::Auto {
    auto_daily: U256::from_limbs([1_000_000, 0, 0, 0]),
};

fn u(v: u64) -> U256 {
    U256::from(v)
}

pub(crate) fn body(budget: &str, daily: &str, sellers: &[&str], expires_at: u64) -> MandateBody {
    MandateBody {
        v: 1,
        kind: MANDATE_KIND.into(),
        id: "m-2-aaaaaaaa".into(),
        chain_id: 8453,
        owner: OWNER.into(),
        agent: "claude-code".into(),
        agent_address: AGENT_ADDR.into(),
        budget: budget.into(),
        daily: daily.into(),
        sellers: sellers.iter().map(|s| s.to_string()).collect(),
        expires_at,
        issued_at: 1,
        prev: String::new(),
        revoked: false,
        auto_per_tx: None,
    }
}

fn req(project: &str, amount: &str) -> PaymentRequest {
    serde_json::from_value(serde_json::json!({
        "id": "req-1", "token": "USDC", "to": "0x4444444444444444444444444444444444444444",
        "amount": amount, "memo": "", "created": NOW, "kind": "x402",
        "resource": "https://data.example/tide", "chain_id": 8453, "account": 0,
        "from": FROM, "taint_checked": true, "tainted_from": "", "project": project,
    }))
    .unwrap()
}

fn ctx(verdict: Verdict, mandate: Option<MandateBody>, amount: u64) -> AgentContext {
    AgentContext {
        verdict,
        mandate: mandate.map(|body| ActiveMandate {
            id: "m-2-aaaaaaaa".into(),
            stem: "m-1-stem".into(),
            body,
            stale: false,
        }),
        owner: WalletOwner::parse(OWNER).unwrap(),
        chain_id: 8453,
        seller: SELLER.into(),
        amount: Some(u(amount)),
        taint_clean: true,
    }
}

fn registered() -> Verdict {
    Verdict::Registered {
        id: "claude-code".into(),
        address: AGENT_ADDR.into(),
    }
}

fn env(idle: u64) -> Env<'static> {
    Env {
        clock: Clock {
            today: NOW / 86_400,
            now: NOW,
        },
        idle,
        session: SESSION,
        decimals: 6,
    }
}

#[test]
fn mandate_boundaries() {
    let b = body("100", "40", &[], 0);
    let check = |amount: u64, used: (u64, u64)| {
        mandate_outside(
            &b,
            false,
            SELLER,
            Some(u(amount)),
            (u(used.0), u(used.1)),
            NOW,
        )
        .unwrap()
    };
    assert_eq!(check(40, (60, 0)), None, "총액 정확히 = 예산은 허용");
    assert_eq!(check(41, (60, 0)), Some(Outside::Total { left: u(40) }));
    assert_eq!(check(10, (0, 30)), None, "일일 정확히 = 한도는 허용");
    assert_eq!(check(11, (0, 30)), Some(Outside::Daily { left: u(10) }));
    let no_daily = body("100", "0", &[], 0);
    assert_eq!(
        mandate_outside(
            &no_daily,
            false,
            SELLER,
            Some(u(100)),
            (U256::ZERO, u(99)),
            NOW
        )
        .unwrap(),
        None,
        "일일 0은 한도 없음"
    );
}

#[test]
fn mandate_order_and_expiry() {
    let at = |expires_at| body("100", "0", &[SELLER], expires_at);
    let zero = (U256::ZERO, U256::ZERO);
    let check = |b: &MandateBody, stale, seller, amount| {
        mandate_outside(b, stale, seller, amount, zero, NOW).unwrap()
    };
    assert_eq!(check(&at(NOW + 1), false, SELLER, Some(u(1))), None);
    assert_eq!(
        check(&at(NOW), false, SELLER, Some(u(1))),
        Some(Outside::Expired)
    );
    assert_eq!(
        check(&at(0), false, SELLER, Some(u(1))),
        None,
        "0은 기한 없음"
    );
    assert_eq!(
        check(&at(0), true, SELLER, Some(u(1))),
        Some(Outside::Stale)
    );
    assert_eq!(
        check(&at(NOW), false, "https://x.example", Some(u(1))),
        Some(Outside::Expired),
        "만료가 판매자보다 먼저"
    );
    assert_eq!(
        check(&at(0), false, "https://x.example", Some(u(1))),
        Some(Outside::Seller)
    );
    assert_eq!(check(&at(0), false, "", Some(u(1))), Some(Outside::Seller));
    assert_eq!(check(&at(0), false, SELLER, None), Some(Outside::Token));
    assert_eq!(
        check(&at(0), false, "https://x.example", None),
        Some(Outside::Seller),
        "판매자가 토큰보다 먼저"
    );
    let open = body("100", "0", &[], 0);
    assert_eq!(
        check(&open, false, "https://x.example", Some(u(1))),
        None,
        "빈 목록은 판매자 제한 없음"
    );
    assert!(mandate_outside(
        &body("x", "0", &[], 0),
        false,
        SELLER,
        Some(u(1)),
        zero,
        NOW
    )
    .is_err());
}

#[test]
fn outside_message_has_prefix() {
    let msg = outside_message(&Outside::Total { left: u(1_500_000) }, 6);
    assert!(
        msg.starts_with("[AI 예산 밖]") || msg.starts_with("[Outside AI budget]"),
        "{msg}"
    );
    assert!(msg.contains("1.5"));
}

#[test]
fn human_project_budget_opens_project_and_charges_mandate() {
    let mut o = OwnerAgentSpend::default();
    let r = req("port-report", "0.01");
    let c = ctx(registered(), Some(body("100000", "0", &[], 0)), 10_000);
    assert!(apply_plan(&mut o, &r, &c, Mode::Human(Some(u(50_000))), env(600)).unwrap());
    let key = crate::project::project_key("claude-code", FROM, "port-report");
    assert_eq!(o.projects[&key].spent, "10000");
    assert_eq!(
        o.mandates["m-1-stem"].used(NOW / 86_400).unwrap().0,
        u(10_000)
    );
    let keyless = ctx(Verdict::Keyless, None, 10_000);
    let mut empty = OwnerAgentSpend::default();
    assert!(apply_plan(
        &mut empty,
        &r,
        &keyless,
        Mode::Human(Some(u(50_000))),
        env(600)
    )
    .is_err());
}

#[test]
fn outside_mandate_refuses_before_any_charge() {
    let mut o = OwnerAgentSpend::default();
    let r = req("port-report", "0.01");
    let c = ctx(registered(), Some(body("5000", "0", &[], 0)), 10_000);
    let err = apply_plan(&mut o, &r, &c, Mode::Human(Some(u(50_000))), env(600)).unwrap_err();
    assert!(err.starts_with("[AI 예산 밖]") || err.starts_with("[Outside AI budget]"));
    assert_eq!(o, OwnerAgentSpend::default());
}

#[test]
fn project_mode_needs_an_open_covering_project() {
    let r = req("port-report", "0.01");
    let c = ctx(registered(), None, 10_000);
    let mut o = OwnerAgentSpend::default();
    assert_eq!(
        apply_plan(&mut o, &r, &c, Mode::Project, env(600)).unwrap_err(),
        crate::session::NEEDS_PASSWORD
    );
    apply_plan(&mut o, &r, &c, Mode::Human(Some(u(25_000))), env(600)).unwrap();
    let mut next = req("port-report", "0.01");
    next.id = "req-2".into();
    assert!(apply_plan(&mut o, &next, &c, Mode::Project, env(600)).unwrap());
    let mut over = req("port-report", "0.01");
    over.id = "req-3".into();
    assert_eq!(
        apply_plan(&mut o, &over, &c, Mode::Project, env(600)).unwrap_err(),
        crate::session::NEEDS_PASSWORD,
        "잔액을 넘으면 사람에게"
    );
    let keyless = ctx(Verdict::Keyless, None, 10_000);
    assert!(apply_plan(&mut o, &next, &keyless, Mode::Project, env(600)).is_err());
}

#[test]
fn auto_path_never_bypasses_open_project_and_human_joins_only_x402_usdc() {
    let r = req("port-report", "0.01");
    let c = ctx(registered(), None, 10_000);
    let mut o = OwnerAgentSpend::default();
    assert!(
        !apply_plan(&mut o, &r, &c, AUTO, env(600)).unwrap(),
        "열린 프로젝트가 없으면 예약 없음"
    );
    apply_plan(&mut o, &r, &c, Mode::Human(Some(u(100_000))), env(600)).unwrap();
    let mut next = r.clone();
    next.id = "req-2".into();
    assert_eq!(
        apply_plan(&mut o, &next, &c, AUTO, env(600)).unwrap_err(),
        crate::session::NEEDS_PASSWORD,
        "열린 프로젝트가 있으면 전역 자율로 합류·초과 차감할 수 없다"
    );
    // 같은 프로젝트 이름이 붙은 직접 송금(transfer)은 프로젝트 예산 대상이 아니므로 전역 자율 경로를 막지 않는다.
    let mut transfer = next.clone();
    transfer.id = "req-3".into();
    transfer.kind = "transfer".into();
    assert!(!apply_plan(&mut o, &transfer, &c, AUTO, env(600)).unwrap());
    // 사람이 «이 결제만» 승인한 x402 USDC는 열린 프로젝트에 합산되지만 transfer는 무시된다.
    assert!(apply_plan(&mut o, &next, &c, Mode::Human(None), env(600)).unwrap());
    assert!(!apply_plan(&mut o, &transfer, &c, Mode::Human(None), env(600)).unwrap());
    let key = crate::project::project_key("claude-code", FROM, "port-report");
    assert_eq!(o.projects[&key].spent, "20000");
}

#[test]
fn tags_and_links() {
    let r = req("port-report", "0.01");
    let c = ctx(registered(), Some(body("1", "0", &[], 0)), 1);
    let tag = c.tag(&r).unwrap();
    assert_eq!(
        (
            tag.agent.as_str(),
            tag.project.as_str(),
            tag.mandate.as_str()
        ),
        ("claude-code", "port-report", "m-2-aaaaaaaa")
    );
    assert!(ctx(Verdict::Keyless, None, 1).tag(&r).is_none());
    let bad_project = req(" bad", "0.01");
    assert_eq!(c.tag(&bad_project).unwrap().project, "");
    let ok = |x402: Option<crate::x402::X402Payment>, tx: &str| -> Result<PaymentResult, String> {
        Ok(PaymentResult {
            id: "r".into(),
            status: "approved".into(),
            tx_hash: tx.into(),
            detail: String::new(),
            x402,
        })
    };
    assert_eq!(link_of(&ok(None, "0xtx")), Some("0xtx".into()));
    let payment: crate::x402::X402Payment = serde_json::from_value(serde_json::json!({
        "signature": "0x", "authorization": {"from": FROM, "to": FROM, "value": "1",
        "validAfter": "0", "validBefore": "1", "nonce": "0xnonce"}
    }))
    .unwrap();
    assert_eq!(link_of(&ok(Some(payment), "")), Some("0xnonce".into()));
    assert_eq!(link_of(&Err("x".into())), None);
}
