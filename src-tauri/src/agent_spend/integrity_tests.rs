// AI 예산 장부 기준점 — 지우거나 되돌린 장부를 손상으로 막고, 새로 시작하면 내역으로 다시 센다.
use super::repair::{health_at, quarantine_locked, Health};
use super::*;
use crate::history::HistoryEntry;
use alloy::primitives::U256;
use std::collections::BTreeMap;

const OWNER: &str = "0x1111111111111111111111111111111111111111";
const DAY: u64 = 20_000;

fn owner() -> WalletOwner {
    WalletOwner::parse(OWNER).unwrap()
}

fn clock() -> Clock {
    Clock {
        today: DAY,
        now: DAY * 86_400 + 10,
    }
}

fn spend(path: &PathBuf, id: &str, amount: u64) {
    update_locked(path, &owner(), clock(), |s, c| {
        s.mandates
            .entry("m".into())
            .or_default()
            .reserve(id, U256::from(amount), c.today, c.now)
    })
    .unwrap();
}

#[test]
fn deleting_or_restoring_the_budget_ledger_blocks_until_started_over() {
    let dir = crate::store::test_dir::use_temp("agent-spend-anchor");
    let path = dir.0.join("agent_spend.json");
    spend(&path, "r1", 3);
    let early = std::fs::read(&path).unwrap();
    spend(&path, "r2", 4);
    std::fs::write(&path, &early).unwrap();
    assert_eq!(health_at(&path, DAY), Health::Damaged);
    assert!(update_locked(&path, &owner(), clock(), |_, _| Ok(())).is_err());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(health_at(&path, DAY), Health::Damaged);
    assert!(read_ledger(&path, DAY).is_err());
    // 사람이 확인하고 새로 시작하면 기준점도 지워 처음 상태가 된다.
    assert!(quarantine_locked(&path, clock()).unwrap());
    assert_eq!(health_at(&path, DAY), Health::Ok);
    spend(&path, "r3", 1);
    assert_eq!(health_at(&path, DAY), Health::Ok);
}

#[test]
fn a_ledger_from_before_anchoring_is_still_read() {
    let dir = crate::store::test_dir::use_temp("agent-spend-legacy");
    let path = dir.0.join("agent_spend.json");
    let raw = format!(
        r#"{{"v":1,"by_owner":{{"{OWNER}":{{"mandates":{{"m":{{"total":"5","by_day":{{"{DAY}":"5"}}}}}}}}}}}}"#
    );
    std::fs::write(&path, raw).unwrap();
    assert_eq!(health_at(&path, DAY), Health::Ok);
    spend(&path, "r1", 1);
    let file = read_ledger(&path, DAY).unwrap();
    assert_eq!(file.by_owner[OWNER].mandates["m"].total, "6");
}

fn row(id: &str, mandate: &str, amount: &str, status: &str, day: u64) -> HistoryEntry {
    HistoryEntry {
        id: id.into(),
        mandate: mandate.into(),
        token: "USDC".into(),
        amount: amount.into(),
        status: status.into(),
        reserved_day: day,
        ..Default::default()
    }
}

#[test]
fn history_recount_groups_versions_into_their_stem() {
    let members = BTreeMap::from([
        ("s1".to_string(), vec!["v1".to_string(), "v2".to_string()]),
        ("s2".to_string(), vec!["w1".to_string()]),
    ]);
    let rows = [
        row("a", "v1", "1", "settled", DAY - 1),
        row("b", "v2", "2", "signed", DAY),
        row("b", "v2", "2", "signed", DAY),
        row("c", "v2", "4", "expired", DAY),
        row("d", "w1", "0.5", "sent", DAY),
        row("e", "old", "8", "signed", DAY),
        row("f", "", "16", "signed", DAY),
    ];
    let usage = rebuild::usage_by_stem(&rows, &members, 6).unwrap();
    assert_eq!(usage["s1"].total, "3000000");
    assert_eq!(usage["s1"].by_day[&(DAY - 1)], "1000000");
    assert_eq!(usage["s1"].by_day[&DAY], "2000000");
    assert_eq!(usage["s2"].total, "500000");
    assert_eq!(usage.len(), 2);
}
