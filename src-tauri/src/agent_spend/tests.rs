use super::reconcile::{self, AttemptHint};
use super::*;
use alloy::primitives::U256;
use std::collections::HashSet;

const OWNER: &str = "0x1111111111111111111111111111111111111111";
const DAY: u64 = 20_000;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn owner() -> WalletOwner {
    WalletOwner::parse(OWNER).unwrap()
}

fn clock(now: u64) -> Clock {
    Clock {
        today: now / 86_400,
        now,
    }
}

#[test]
fn reserve_then_refund_happens_once() {
    let mut o = OwnerAgentSpend::default();
    let usage = o.mandates.entry("m-1".into()).or_default();
    usage.reserve("r1", u(300), DAY, 1).unwrap();
    usage.reserve("r2", u(200), DAY, 1).unwrap();
    assert_eq!(usage.used(DAY).unwrap(), (u(500), u(500)));
    assert!(o.refund("r1").unwrap());
    assert!(!o.refund("r1").unwrap(), "같은 id는 두 번 환불하지 않는다");
    assert!(!o.refund("missing").unwrap());
    let usage = &o.mandates["m-1"];
    assert_eq!(usage.used(DAY).unwrap(), (u(200), u(200)));
    assert_eq!(usage.charges["r1"].state, STATE_REFUNDED);
}

#[test]
fn duplicate_reservation_is_refused_unless_refunded() {
    let mut usage = Usage::default();
    usage.reserve("r1", u(1), DAY, 1).unwrap();
    assert!(usage.reserve("r1", u(1), DAY, 1).is_err());
    assert!(usage.reserve("", u(1), DAY, 1).is_err());
    let mut o = OwnerAgentSpend::default();
    o.mandates.insert("m".into(), usage);
    o.refund("r1").unwrap();
    // 자율 승인이 사람에게 넘긴 뒤 같은 요청을 다시 승인할 수 있다.
    o.mandates
        .get_mut("m")
        .unwrap()
        .reserve("r1", u(5), DAY, 2)
        .unwrap();
    assert_eq!(o.mandates["m"].used(DAY).unwrap(), (u(5), u(5)));
    assert!(o.refund("r1").unwrap());
    assert_eq!(o.mandates["m"].used(DAY).unwrap(), (U256::ZERO, U256::ZERO));
}

#[test]
fn spent_is_final_except_one_refund() {
    let mut o = OwnerAgentSpend::default();
    o.mandates
        .entry("m".into())
        .or_default()
        .reserve("r", u(7), DAY, 1)
        .unwrap();
    assert!(o.mark_spent("r", " 0xABC "));
    assert_eq!(o.mandates["m"].charges["r"].link, "0xabc");
    assert!(
        !o.mark_spent("r", "0xdef"),
        "확정된 건의 링크를 바꾸지 않는다"
    );
    assert!(o.refund("r").unwrap());
    assert!(!o.mark_spent("r", "0xabc"), "환불된 건을 되살리지 않는다");
    assert!(!o.refund("r").unwrap());
}

#[test]
fn refund_covers_mandate_and_project_together() {
    let mut o = OwnerAgentSpend::default();
    o.mandates
        .entry("m".into())
        .or_default()
        .reserve("r", u(4), DAY, 1)
        .unwrap();
    let mut p = sample_project();
    p.reserve("r", u(4), DAY, 1).unwrap();
    o.projects.insert("k".into(), p);
    assert_eq!(o.projects["k"].remaining().unwrap(), u(6));
    assert!(o.refund("r").unwrap());
    assert_eq!(o.projects["k"].remaining().unwrap(), u(10));
    assert_eq!(o.mandates["m"].used(DAY).unwrap().0, U256::ZERO);
}

pub(crate) fn sample_project() -> ProjectBudget {
    ProjectBudget {
        project: "p".into(),
        agent: "codex".into(),
        agent_address: "0xaa".into(),
        chain_id: 8453,
        from: OWNER.into(),
        budget: "10".into(),
        spent: "0".into(),
        sellers: vec![],
        opened_at: 1,
        last_active: 1,
        closed: false,
        session: "s".into(),
        charges: Default::default(),
    }
}

#[test]
fn ledger_parse_rejects_duplicates_versions_and_bad_values() {
    let ok = format!(
        r#"{{"v":1,"by_owner":{{"{OWNER}":{{"mandates":{{"m":{{"total":"5","by_day":{{"{DAY}":"5"}},"charges":{{"r":{{"amount":"5","day":{DAY},"state":"spent"}}}}}}}}}}}}}}"#
    );
    let file = parse_ledger(&ok, DAY).unwrap();
    assert_eq!(
        file.by_owner[OWNER].mandates["m"].used(DAY).unwrap(),
        (u(5), u(5))
    );
    let bad = [
        ok.replace(r#""v":1"#, r#""v":2"#),
        format!(r#"{{"v":1,"by_owner":{{"{OWNER}":{{}},"{OWNER}":{{}}}}}}"#),
        format!(
            r#"{{"v":1,"by_owner":{{"{OWNER}":{{"mandates":{{"m":{{"total":"1"}},"m":{{"total":"2"}}}}}}}}}}"#
        ),
        ok.replace(
            r#""r":{"#,
            r#""r":{"amount":"1","day":1,"state":"spent"},"r":{"#,
        ),
        ok.replace(r#""total":"5""#, r#""total":"-5""#),
        ok.replace(r#""state":"spent""#, r#""state":"gone""#),
        ok.replace(&format!(r#""day":{DAY}"#), &format!(r#""day":{}"#, DAY + 1)),
        ok.replace(r#""total":"5""#, r#""total":"5","extra":1"#),
        r#"{"v":1,"by_owner":{"0xnot":{}}}"#.to_string(),
    ];
    for raw in bad {
        assert!(parse_ledger(&raw, DAY).is_err(), "{raw}");
    }
}

#[test]
fn serialization_is_deterministic() {
    let mut a = OwnerAgentSpend::default();
    let mut b = OwnerAgentSpend::default();
    for (id, stem) in [("r2", "m-b"), ("r1", "m-a")] {
        a.mandates
            .entry(stem.into())
            .or_default()
            .reserve(id, u(1), DAY, 1)
            .unwrap();
    }
    for (id, stem) in [("r1", "m-a"), ("r2", "m-b")] {
        b.mandates
            .entry(stem.into())
            .or_default()
            .reserve(id, u(1), DAY, 1)
            .unwrap();
    }
    let file = |o| AgentSpendFile {
        v: LEDGER_VERSION,
        by_owner: [(OWNER.to_string(), o)].into(),
    };
    let (ja, jb) = (
        serde_json::to_string(&file(a)).unwrap(),
        serde_json::to_string(&file(b)).unwrap(),
    );
    assert_eq!(ja, jb);
    assert!(ja.find("m-a").unwrap() < ja.find("m-b").unwrap());
    assert_eq!(
        parse_ledger(&ja, DAY).unwrap(),
        serde_json::from_str(&jb).unwrap()
    );
}

#[test]
fn reconcile_refunds_unspent_links_and_settles_stale_reservations() {
    let now = DAY * 86_400 + 5_000;
    let mut o = OwnerAgentSpend::default();
    let usage = o.mandates.entry("m".into()).or_default();
    for id in ["spent", "gone", "sent", "unknown", "fresh"] {
        usage.reserve(id, u(1), DAY, 0).unwrap();
    }
    usage.charges.get_mut("fresh").unwrap().at = now;
    o.mark_spent("spent", "0xNONCE");
    let unspent: HashSet<String> = ["0xnonce".to_string()].into();
    let hint = |id: &str| match id {
        "gone" => AttemptHint::NotSent,
        "sent" => AttemptHint::Sent("0xhash".into()),
        "fresh" => AttemptHint::NotSent,
        _ => AttemptHint::Unknown,
    };
    assert!(reconcile::apply(&mut o, DAY, now, &unspent, hint).unwrap());
    let c = &o.mandates["m"].charges;
    assert_eq!(c["spent"].state, STATE_REFUNDED);
    assert_eq!(c["gone"].state, STATE_REFUNDED);
    assert_eq!(
        (c["sent"].state.as_str(), c["sent"].link.as_str()),
        (STATE_SPENT, "0xhash")
    );
    assert_eq!(c["unknown"].state, STATE_RESERVED);
    assert_eq!(
        c["fresh"].state, STATE_RESERVED,
        "막 잡은 예약은 건드리지 않는다"
    );
    assert_eq!(o.mandates["m"].used(DAY).unwrap().0, u(3));
    // 두 번째 정리는 아무것도 바꾸지 않는다.
    assert!(!reconcile::apply(&mut o, DAY, now, &unspent, hint).unwrap());
}

#[test]
fn attempt_records_map_to_hints() {
    use crate::policy::*;
    let rec = |state: &str, status: &str| AttemptRecord {
        v: ATTEMPT_VERSION,
        id: "r".into(),
        state: state.into(),
        kind: KIND_X402.into(),
        chain_id: 8453,
        started: 0,
        updated: 0,
        status: status.into(),
        tx_hash: "0xtx".into(),
        detail: String::new(),
        x402: Some(serde_json::json!({"authorization":{"nonce":"0xn"}})),
    };
    assert_eq!(
        reconcile::hint_from(&rec(ATTEMPT_FAILED, "failed")),
        AttemptHint::NotSent
    );
    assert_eq!(
        reconcile::hint_from(&rec(ATTEMPT_HANDED, "")),
        AttemptHint::NotSent
    );
    assert_eq!(
        reconcile::hint_from(&rec(ATTEMPT_SENDING, "")),
        AttemptHint::Unknown
    );
    assert_eq!(
        reconcile::hint_from(&rec(ATTEMPT_DONE, "approved")),
        AttemptHint::Sent("0xn".into())
    );
    assert_eq!(
        reconcile::hint_from(&rec(ATTEMPT_DONE, "rejected")),
        AttemptHint::NotSent
    );
    let mut transfer = rec(ATTEMPT_UNKNOWN, "unknown");
    transfer.x402 = None;
    assert_eq!(
        reconcile::hint_from(&transfer),
        AttemptHint::Sent("0xtx".into())
    );
}

#[test]
fn prune_drops_old_days_and_long_closed_projects() {
    let today = DAY;
    let now = today * 86_400;
    let mut o = OwnerAgentSpend::default();
    let usage = o.mandates.entry("m".into()).or_default();
    usage
        .reserve("old", u(2), today - KEEP_DAYS - 1, 0)
        .unwrap();
    usage.reserve("stuck", u(4), today - KEEP_DAYS - 1, 0).unwrap();
    usage.reserve("new", u(3), today, 0).unwrap();
    o.mark_spent("old", "0xaa");
    let mut closed = sample_project();
    closed.closed = true;
    closed.last_active = now - CLOSED_KEEP_SECS - 1;
    o.projects.insert("closed".into(), closed);
    o.projects.insert("open".into(), sample_project());
    o.prune(today, now);
    let usage = &o.mandates["m"];
    assert_eq!(
        usage.used(today).unwrap(),
        (u(9), u(3)),
        "전체 합계는 남는다"
    );
    assert!(!usage.charges.contains_key("old"));
    assert!(
        usage.charges.contains_key("stuck"),
        "결말 모름 예약은 사람이 풀 때까지 남는다"
    );
    assert_eq!(usage.by_day.len(), 1);
    assert!(!o.projects.contains_key("closed"));
    assert!(o.projects.contains_key("open"));
}

#[test]
fn update_writes_only_on_change_and_never_on_error() {
    let dir = crate::store::test_dir::use_temp("agent-spend-update");
    let path = dir.0.join("agent_spend.json");
    let c = clock(DAY * 86_400 + 10);
    let o = owner();
    update_locked(&path, &o, c, |_, _| Ok(())).unwrap();
    assert!(!path.exists(), "바뀐 것이 없으면 쓰지 않는다");
    let err: Result<(), String> = update_locked(&path, &o, c, |s, c| {
        s.mandates
            .entry("m".into())
            .or_default()
            .reserve("r", u(1), c.today, c.now)?;
        Err("stop".into())
    });
    assert!(err.is_err());
    assert!(!path.exists(), "실패한 변경은 쓰지 않는다");
    update_locked(&path, &o, c, |s, c| {
        s.mandates
            .entry("m".into())
            .or_default()
            .reserve("r", u(9), c.today, c.now)
    })
    .unwrap();
    let file = read_ledger(&path, c.today).unwrap();
    assert_eq!(
        file.by_owner[OWNER].mandates["m"].used(c.today).unwrap().0,
        u(9)
    );
    assert!(update_locked(&path, &o, c, |s, _| s.refund("r")).unwrap());
    assert!(!update_locked(&path, &o, c, |s, _| s.refund("r")).unwrap());
    std::fs::write(&path, "{broken").unwrap();
    assert!(
        update_locked(&path, &o, c, |_, _| Ok(())).is_err(),
        "손상된 장부는 덮어쓰지 않는다"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
}

#[test]
fn ledger_errors_tell_damage_from_clock() {
    let ok = format!(
        r#"{{"v":1,"by_owner":{{"{OWNER}":{{"mandates":{{"m":{{"total":"5","by_day":{{"{DAY}":"5"}}}}}}}}}}}}"#
    );
    assert_eq!(parse_ledger(&ok, DAY - 1).unwrap_err(), clock_behind());
    assert_eq!(parse_ledger("{broken", DAY).unwrap_err(), damaged());
    assert_eq!(
        parse_ledger(&ok.replace(r#""total":"5""#, r#""total":"x""#), DAY).unwrap_err(),
        damaged()
    );
}

#[test]
fn clock_repair_pulls_dates_and_keeps_amounts() {
    use repair::{health_at, pull_locked, Health};
    let dir = crate::store::test_dir::use_temp("agent-spend-clock");
    let path = dir.0.join("agent_spend.json");
    let later = clock((DAY + 2) * 86_400 + 50);
    let o = owner();
    update_locked(&path, &o, later, |s, c| {
        s.mandates
            .entry("m".into())
            .or_default()
            .reserve("r", u(7), c.today, c.now)?;
        let mut p = sample_project();
        p.opened_at = c.now;
        p.last_active = c.now;
        p.reserve("r", u(7), c.today, c.now)?;
        s.projects.insert("p".into(), p);
        Ok(())
    })
    .unwrap();
    let now = clock(DAY * 86_400 + 10);
    assert_eq!(health_at(&path, later.today), Health::Ok);
    assert_eq!(health_at(&path, now.today), Health::Clock);
    assert!(update_locked(&path, &o, now, |_, _| Ok(())).is_err());
    pull_locked(&path, now).unwrap();
    assert_eq!(health_at(&path, now.today), Health::Ok);
    let file = read_ledger(&path, now.today).unwrap();
    let s = &file.by_owner[OWNER];
    assert_eq!(s.mandates["m"].used(now.today).unwrap(), (u(7), u(7)));
    assert_eq!(s.mandates["m"].charges["r"].at, now.now);
    assert_eq!(s.projects["p"].last_active, now.now);
    assert_eq!(s.projects["p"].spent, "7");
}

#[test]
fn damaged_ledger_is_kept_aside_once() {
    use repair::{health_at, quarantine_locked, Health};
    let dir = crate::store::test_dir::use_temp("agent-spend-damaged");
    let path = dir.0.join("agent_spend.json");
    let c = clock(DAY * 86_400);
    assert!(!quarantine_locked(&path, c).unwrap(), "없으면 할 일이 없다");
    std::fs::write(&path, "{broken").unwrap();
    assert_eq!(health_at(&path, c.today), Health::Damaged);
    assert!(quarantine_locked(&path, c).unwrap());
    assert!(!path.exists());
    let kept = dir.0.join(format!("agent_spend.json.broken.{}", c.now));
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "{broken");
    assert_eq!(health_at(&path, c.today), Health::Ok);
    update_locked(&path, &owner(), c, |s, c| {
        s.mandates
            .entry("m".into())
            .or_default()
            .reserve("r", u(1), c.today, c.now)
    })
    .unwrap();
    assert!(
        !quarantine_locked(&path, c).unwrap(),
        "멀쩡한 장부는 옮기지 않는다"
    );
    assert!(path.exists());
}

#[test]
fn unresolved_reservations_are_released_only_when_stale() {
    let now = DAY * 86_400 + 5_000;
    let mut o = OwnerAgentSpend::default();
    let old = now - reconcile::STALE_RESERVED_SECS - 1;
    let usage = o.mandates.entry("m".into()).or_default();
    usage.reserve("stuck", u(4), DAY, old).unwrap();
    usage.reserve("live", u(2), DAY, now).unwrap();
    usage.reserve("gone", u(1), DAY, old).unwrap();
    let mut p = sample_project();
    p.reserve("stuck", u(4), DAY, old).unwrap();
    o.projects.insert("p".into(), p);
    o.mark_spent("gone", "0xbb");
    assert_eq!(o.mandates["m"].unresolved(now).unwrap(), u(4));
    assert!(o.release_unresolved("m", now).unwrap());
    assert!(!o.release_unresolved("m", now).unwrap());
    assert_eq!(o.mandates["m"].unresolved(now).unwrap(), U256::ZERO);
    assert_eq!(o.mandates["m"].used(DAY).unwrap(), (u(3), u(3)));
    assert_eq!(o.projects["p"].charges["stuck"].state, STATE_REFUNDED);
    assert!(!o.release_unresolved("none", now).unwrap());
}

#[test]
fn usdc_text_trims_zeros() {
    assert_eq!(usdc_text(u(1_500_000), 6), "1.5");
    assert_eq!(usdc_text(u(2_000_000), 6), "2");
    assert_eq!(usdc_text(U256::ZERO, 6), "0");
    assert_eq!(usdc_text(u(1), 6), "0.000001");
}
