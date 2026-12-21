// 사용액 장부 기준점 — 삭제·되돌림·변조를 최초 실행과 구분하고 내역으로 다시 세는지 확인한다.
use super::ledger::Reservation;
use super::*;
use crate::finance::{FinanceOp, TEST_GATE};
use crate::history::HistoryEntry;
use crate::store::test_dir;
use crate::wallet::identity::current_root_owner;
use std::fs;

const PAYEE: &str = "0x1111111111111111111111111111111111111111";

async fn reserve_as(op: FinanceOp, units: u64) -> Result<Reservation, String> {
    let owner = current_root_owner().unwrap();
    let permit = FINANCE_GATE.try_enter(op).unwrap();
    reserve_spend(
        &permit,
        &owner,
        "USDC",
        U256::from(units * 1_000_000),
        U256::MAX,
        U256::MAX,
        6,
    )
    .await
}

/// 예약하고 서명 내역까지 남긴다(실제 결제와 같은 두 증거).
async fn pay(units: u64) -> Reservation {
    let res = reserve_as(FinanceOp::ManualSend, units).await.unwrap();
    let from = current_root_owner().unwrap().to_string();
    crate::history::log_signed(&from, "USDC", PAYEE, &units.to_string(), "0x01", &res).unwrap();
    res
}

fn today_usdc() -> U256 {
    let view = serde_json::to_value(get_today_spend().unwrap()).unwrap();
    parse_usdc_nonneg(view["usdc"].as_str().unwrap(), 6).unwrap()
}

fn units(n: u64) -> U256 {
    U256::from(n * 1_000_000)
}

#[tokio::test]
async fn deleting_the_ledger_recounts_from_history_and_pauses_auto_approval() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-deleted");
    crate::wallet::fixture_wallet();
    assert_eq!(today_usdc(), U256::ZERO);
    let _ = pay(1).await;
    let _ = pay(2).await;
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(today_usdc(), units(3));
    let err = reserve_as(FinanceOp::AutoApproval, 1).await.unwrap_err();
    assert_eq!(err, recovered_message());
    let _ = pay(1).await;
    assert_eq!(today_usdc(), units(4));
}

#[tokio::test]
async fn restoring_an_earlier_copy_or_editing_it_is_caught() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-rollback");
    crate::wallet::fixture_wallet();
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    let _ = pay(1).await;
    let early = fs::read(&path).unwrap();
    let _ = pay(2).await;
    fs::write(&path, &early).unwrap();
    assert_eq!(today_usdc(), units(3));
    let edited = String::from_utf8(fs::read(&path).unwrap())
        .unwrap()
        .replace("3000000", "0");
    fs::write(&path, edited).unwrap();
    assert_eq!(today_usdc(), units(3));
}

#[tokio::test]
async fn first_run_and_files_from_earlier_versions_are_trusted_as_before() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-legacy");
    crate::wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    let day = current_day();
    let legacy = serde_json::json!({
        "v": 2,
        "by_owner": { owner.as_str(): { "day": day, "usdc": "5000000", "eth": "0" } }
    });
    fs::write(&path, legacy.to_string()).unwrap();
    assert_eq!(today_usdc(), units(5));
    crate::session::unlock_for_test().unwrap();
    let _ = reserve_as(FinanceOp::AutoApproval, 1).await.unwrap();
    assert_eq!(today_usdc(), units(6));
}

#[tokio::test]
async fn refunds_after_recovery_return_each_reservation_once() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-refund");
    crate::wallet::fixture_wallet();
    let res = pay(2).await;
    fs::remove_file(storage::spend_path(active_chain().chain_id).unwrap()).unwrap();
    assert!(refund_reservation(&res).await.unwrap());
    assert!(!refund_reservation(&res).await.unwrap());
    assert_eq!(today_usdc(), U256::ZERO);
}

#[tokio::test]
async fn an_unreachable_keychain_blocks_payments() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-keychain");
    crate::wallet::fixture_wallet();
    crate::secure_store::set_failing(true);
    assert!(get_today_spend().is_err());
    assert!(reserve_as(FinanceOp::ManualSend, 1).await.is_err());
    crate::secure_store::set_failing(false);
    assert!(!storage::spend_path(active_chain().chain_id).unwrap().exists());
}

fn row(id: &str, token: &str, amount: &str, status: &str, checked: bool) -> HistoryEntry {
    HistoryEntry {
        id: id.into(),
        token: token.into(),
        amount: amount.into(),
        status: status.into(),
        checked,
        ..Default::default()
    }
}

#[test]
fn recount_keeps_open_reservations_and_marks_returned_ones() {
    let rows = [
        row("a", "USDC", "1", "signed", false),
        row("b", "USDC", "2", "refund_pending", false),
        row("c", "USDC", "4", "expired", true),
        row("d", "USDC", "8", "failed", false),
        row("e", "ETH", "0.5", "sent", false),
        // 보관 파일과 본 파일에 같은 예약이 함께 있으면 한 번만 센다.
        row("a", "USDC", "1", "settled", true),
    ];
    let (usdc, eth, refunded) = recover::totals(&rows, 6).unwrap();
    assert_eq!(usdc, units(7));
    assert_eq!(eth, U256::from(500_000_000_000_000_000u64));
    assert_eq!(refunded, vec!["d".to_string()]);
    assert!(recover::totals(&[row("x", "USDC", "abc", "signed", false)], 6).is_err());
    let clash = [
        row("y", "USDC", "1", "signed", false),
        row("y", "USDC", "9", "signed", false),
    ];
    assert!(recover::totals(&clash, 6).is_err());
}
