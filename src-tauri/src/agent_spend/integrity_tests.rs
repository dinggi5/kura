// AI 예산 장부 기준점 — 지우거나 되돌린 장부를 손상으로 막고, 키체인 오류와 구분하며, 새로 시작하면 내역으로 다시 센다.
use super::repair::{health_at, quarantine_locked, Health};
use super::*;
use crate::history::HistoryEntry;
use alloy::primitives::U256;
use std::collections::{BTreeMap, HashSet};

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
fn keychain_errors_report_keychain_health_and_never_quarantine_valid_ledger() {
    let dir = crate::store::test_dir::use_temp("agent-spend-keychain");
    let path = dir.0.join("agent_spend.json");
    spend(&path, "r1", 5);
    let before = std::fs::read(&path).unwrap();
    crate::secure_store::set_failing(true);
    assert_eq!(health_at(&path, DAY), Health::Keychain);
    assert!(!quarantine_locked(&path, clock()).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    crate::secure_store::set_failing(false);
    assert_eq!(health_at(&path, DAY), Health::Ok);
}

#[cfg(unix)]
#[test]
fn quarantine_removes_dangling_symlink_too() {
    let dir = crate::store::test_dir::use_temp("agent-spend-symlink");
    let path = dir.0.join("agent_spend.json");
    std::os::unix::fs::symlink(dir.0.join("missing.json"), &path).unwrap();
    assert_eq!(health_at(&path, DAY), Health::Damaged);
    assert!(quarantine_locked(&path, clock()).unwrap());
    assert!(std::fs::symlink_metadata(&path).is_err());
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

fn row(
    id: &str,
    mandate: &str,
    amount: &str,
    status: &str,
    day: u64,
    checked: bool,
    detail: &str,
) -> HistoryEntry {
    HistoryEntry {
        id: id.into(),
        mandate: mandate.into(),
        token: "USDC".into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        reserved_day: day,
        ts: day * 86_400 + 5,
        checked,
        ..Default::default()
    }
}

#[test]
fn history_recount_merges_copies_restores_pending_charges_and_clamps_future_days() {
    let members = BTreeMap::from([
        ("s1".to_string(), vec!["v1".to_string(), "v2".to_string()]),
        ("s2".to_string(), vec!["w1".to_string()]),
    ]);
    let rows = [
        row("a", "v1", "1", "settled", DAY - 1, true, "0xaa"),
        // 보관 사본(signed)과 본 사본(expired, checked)이 겹치면 확정 결말(expired)을 따라 제외한다.
        row("x", "v2", "3", "signed", DAY, false, "0xdead"),
        row("x", "v2", "3", "expired", DAY, true, "0xdead"),
        // 미확정 결제는 링크를 charges에 남겨 추후 온체인 미지출 확정 시 자동 환불되게 한다.
        row("b", "v2", "2", "signed", DAY, false, "0xBB"),
        row("b", "v2", "2", "signed", DAY, false, "0xBB"),
        row("c", "v2", "4", "expired", DAY, true, ""),
        // 미래 일자 기록은 오늘로 당겨 복구 직후 다시 시계 역전에 걸리지 않게 한다.
        row("d", "w1", "0.5", "sent", DAY + 5, false, "0xcc"),
        row("e", "old", "8", "signed", DAY, false, ""),
        row("f", "", "16", "signed", DAY, false, ""),
    ];
    let usage = rebuild::usage_by_stem(&rows, &members, 6, clock()).unwrap();
    assert_eq!(usage["s1"].total, "3000000");
    assert_eq!(usage["s1"].by_day[&(DAY - 1)], "1000000");
    assert_eq!(usage["s1"].by_day[&DAY], "2000000");
    assert_eq!(usage["s1"].charges["b"].link, "0xbb");
    assert_eq!(usage["s2"].total, "500000");
    assert_eq!(usage["s2"].by_day[&DAY], "500000");
    assert_eq!(usage.len(), 2);
    // 복원된 미확정 charge가 온체인 미지출 링크와 맞으면 자동 환불된다.
    let mut owner_spend = OwnerAgentSpend {
        mandates: usage,
        projects: BTreeMap::new(),
    };
    let unspent = HashSet::from(["0xbb".to_string()]);
    assert!(reconcile::apply(&mut owner_spend, DAY, clock().now, &unspent, |_| {
        reconcile::AttemptHint::Unknown
    })
    .unwrap());
    assert_eq!(owner_spend.mandates["s1"].total, "1000000");
}

#[test]
fn replace_rebuilt_failure_restores_damaged_file_and_keeps_blocking() {
    use crate::store::fault::{next, Fail};
    let dir = crate::store::test_dir::use_temp("agent-spend-replace-fail");
    let path = dir.0.join("agent_spend.json");
    spend(&path, "r1", 5);
    std::fs::write(&path, "{broken").unwrap();
    assert_eq!(health_at(&path, DAY), Health::Damaged);
    let usage = BTreeMap::from([(
        "m".to_string(),
        Usage {
            total: "5".into(),
            by_day: BTreeMap::from([(DAY, "5".into())]),
            charges: BTreeMap::new(),
        },
    )]);
    next(Fail::NotWritten);
    assert!(repair::replace_rebuilt_locked(&path, &owner(), usage.clone(), clock()).is_err());
    // 쓰기에 실패했으면 손상 파일과 기준점이 그대로 남아 0으로 열리지 않는다.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
    assert_eq!(health_at(&path, DAY), Health::Damaged);
    assert!(repair::replace_rebuilt_locked(&path, &owner(), usage, clock()).unwrap());
    assert_eq!(health_at(&path, DAY), Health::Ok);
    assert_eq!(read_ledger(&path, DAY).unwrap().by_owner[OWNER].mandates["m"].total, "5");
}
