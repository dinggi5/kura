use super::*;
use crate::agent_spend::{Clock, OwnerAgentSpend};
use crate::ipc::risk::{Risk, UnverifiedField};
use crate::policy::TaintEvidence;
use alloy::primitives::U256;

const FROM: &str = "0x2222222222222222222222222222222222222222";
const AGENT_ADDR: &str = "0x3333333333333333333333333333333333333333";
const SELLER: &str = "https://data.example";
const NOW: u64 = 20_000 * 86_400 + 100;
const SESSION: &str = "boot:1";

fn clock() -> Clock {
    Clock {
        today: NOW / 86_400,
        now: NOW,
    }
}

fn facts(amount: u64) -> Facts<'static> {
    Facts {
        agent: "claude-code",
        agent_address: AGENT_ADDR,
        project: "port-report",
        kind: "x402",
        token: "USDC",
        chain_id: 8453,
        from: FROM,
        seller: SELLER,
        taint_clean: true,
        amount: U256::from(amount),
    }
}

fn opened(budget: u64, amount: u64) -> OwnerAgentSpend {
    let mut o = OwnerAgentSpend::default();
    open_or_raise(
        &mut o,
        &facts(amount),
        U256::from(budget),
        "r0",
        clock(),
        SESSION,
    )
    .unwrap();
    o
}

fn key() -> String {
    project_key("claude-code", FROM, "port-report")
}

#[test]
fn open_check_requires_each_condition() {
    let b = U256::from(100u64);
    assert!(open_check(Some(&facts(10)), b).is_ok());
    assert!(
        open_check(Some(&facts(100)), b).is_ok(),
        "예산 = 금액은 허용"
    );
    assert!(
        open_check(None, b).is_err(),
        "등록 에이전트가 아니면 열 수 없다"
    );
    let cases: Vec<fn(&mut Facts<'static>)> = vec![
        |f| f.project = "",
        |f| f.project = " lead",
        |f| f.kind = "transfer",
        |f| f.token = "ETH",
        |f| f.seller = "",
        |f| f.taint_clean = false,
        |f| f.amount = U256::from(101u64),
    ];
    for change in cases {
        let mut f = facts(10);
        change(&mut f);
        assert!(open_check(Some(&f), b).is_err(), "{f:?}");
    }
    assert!(open_check(Some(&facts(0)), U256::ZERO).is_err());
}

#[test]
fn open_raise_adds_sellers_and_closes_other_projects() {
    let mut o = opened(100, 10);
    let p = &o.projects[&key()];
    assert_eq!((p.budget.as_str(), p.spent.as_str()), ("100", "10"));
    assert_eq!(p.sellers, [SELLER]);
    // 다른 프로젝트를 하나 끼워 넣고, 같은 프로젝트를 늘린다.
    let mut other = p.clone();
    other.project = "other".into();
    o.projects.insert("other".into(), other);
    let mut f = facts(20);
    f.seller = "https://another.example";
    open_or_raise(&mut o, &f, U256::from(150u64), "r1", clock(), SESSION).unwrap();
    let p = &o.projects[&key()];
    assert_eq!((p.budget.as_str(), p.spent.as_str()), ("150", "30"));
    assert_eq!(p.sellers, ["https://another.example", SELLER]);
    assert!(o.projects["other"].closed, "한 번에 프로젝트 하나만 열린다");
    // 이미 쓴 금액 + 이번 금액보다 작은 예산은 거절하고 아무것도 바꾸지 않는다.
    let before = o.clone();
    assert!(open_or_raise(
        &mut o,
        &facts(30),
        U256::from(50u64),
        "r2",
        clock(),
        SESSION
    )
    .is_err());
    assert_eq!(o, before);
}

#[test]
fn open_state_follows_session_and_idle() {
    let o = opened(100, 10);
    let p = &o.projects[&key()];
    assert!(is_open(p, NOW, 60, SESSION));
    assert!(is_open(p, NOW + 59, 60, SESSION));
    assert!(
        !is_open(p, NOW + 60, 60, SESSION),
        "자동 잠금 시간이 지나면 닫힌다"
    );
    assert!(
        is_open(p, NOW + 99_999, 0, SESSION),
        "자동 잠금 0은 시간으로 닫지 않는다"
    );
    assert!(!is_open(p, NOW, 60, "boot:2"), "세션이 잠기면 닫힌다");
    assert!(!is_open(p, NOW, 60, ""));
    let mut o2 = o.clone();
    close_stale(&mut o2, NOW, 60, "boot:2");
    assert!(o2.projects[&key()].closed);
}

#[test]
fn auto_covers_checks_every_condition() {
    let o = opened(100, 10);
    let p = &o.projects[&key()];
    assert!(auto_covers(p, &facts(90)), "잔액과 같은 금액은 허용");
    let cases: Vec<fn(&mut Facts<'static>)> = vec![
        |f| f.amount = U256::from(91u64),
        |f| f.amount = U256::ZERO,
        |f| f.seller = "https://new.example",
        |f| f.taint_clean = false,
        |f| f.project = "port-report-2",
        |f| f.agent = "codex",
        |f| f.agent_address = "0x4444444444444444444444444444444444444444",
        |f| f.chain_id = 84532,
        |f| f.from = "0x5555555555555555555555555555555555555555",
        |f| f.kind = "transfer",
        |f| f.token = "ETH",
    ];
    for change in cases {
        let mut f = facts(10);
        change(&mut f);
        assert!(!auto_covers(p, &f), "{f:?}");
    }
    let mut closed = p.clone();
    closed.closed = true;
    assert!(!auto_covers(&closed, &facts(10)));
}

#[test]
fn only_rapid_risk_is_exempt() {
    assert!(risks_allow(&[]));
    assert!(risks_allow(&[Risk::Rapid { count: 5, mins: 10 }]));
    let others = [
        Risk::Repeat { secs: 3 },
        Risk::AmountChanged {
            secs: 3,
            amount: "1".into(),
        },
        Risk::PayToChanged {
            host: "h".into(),
            known: vec![],
            more: 0,
        },
        Risk::Unverified {
            what: UnverifiedField::Taint,
        },
    ];
    for r in others {
        assert!(
            !risks_allow(&[Risk::Rapid { count: 5, mins: 10 }, r.clone()]),
            "{r:?}"
        );
    }
}

#[test]
fn charge_auto_and_join_reserve_against_the_open_project() {
    let mut o = opened(30, 10);
    assert!(charge_auto(&mut o, &facts(15), "r1", clock(), 60, SESSION).unwrap());
    assert!(
        !charge_auto(&mut o, &facts(15), "r2", clock(), 60, SESSION).unwrap(),
        "잔액 초과"
    );
    assert!(
        !charge_auto(&mut o, &facts(1), "r3", clock(), 60, "boot:2").unwrap(),
        "닫힌 세션"
    );
    assert_eq!(o.projects[&key()].spent, "25");
    // 사람이 «이 결제만» 승인하면 예산을 넘어도 사용액에 더하지만 판매자는 더하지 않는다.
    let mut f = facts(10);
    f.seller = "https://new.example";
    assert!(join_open(&mut o, &f, "r4", clock()).unwrap());
    let p = &o.projects[&key()];
    assert_eq!((p.spent.as_str(), p.sellers.len()), ("35", 1));
    assert_eq!(p.remaining().unwrap(), U256::ZERO);
    let mut none = OwnerAgentSpend::default();
    assert!(!join_open(&mut none, &facts(1), "r5", clock()).unwrap());
}

#[test]
fn join_open_ignores_non_x402_or_non_usdc() {
    let mut o = opened(100, 10);
    let mut transfer = facts(20);
    transfer.kind = "transfer";
    assert!(!join_open(&mut o, &transfer, "r-transfer", clock()).unwrap());

    let mut eth = facts(0);
    eth.token = "ETH";
    assert!(!join_open(&mut o, &eth, "r-eth", clock()).unwrap());

    let p = &o.projects[&key()];
    assert_eq!(p.spent, "10");
    assert_eq!(p.charges.len(), 1);
}

#[test]
fn taint_must_be_checked_and_empty() {
    assert!(taint_clean(&TaintEvidence::clean()));
    assert!(!taint_clean(&TaintEvidence::default()));
    assert!(!taint_clean(&TaintEvidence {
        taint_checked: true,
        tainted_from: None,
    }));
    assert!(!taint_clean(&TaintEvidence {
        taint_checked: true,
        tainted_from: Some("https://x.example|body".into()),
    }));
}

#[test]
fn view_formats_amounts_and_account() {
    let o = opened(1_500_000, 250_000);
    let v = view(&o.projects[&key()], 6).unwrap();
    assert_eq!((v.budget.as_str(), v.spent.as_str()), ("1.5", "0.25"));
    assert_eq!(v.from, FROM);
    let found = open_for(
        &o.projects,
        &FROM.to_ascii_uppercase().replace("0X", "0x"),
        NOW,
        60,
        SESSION,
    );
    assert!(found.is_some());
    assert!(open_for(&o.projects, AGENT_ADDR, NOW, 60, SESSION).is_none());
}
