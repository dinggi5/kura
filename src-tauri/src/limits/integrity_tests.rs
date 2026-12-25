// 사용액 장부 기준점 — 삭제·되돌림·변조·권한 박탈을 최초 실행과 구분하고 내역으로 다시 세는지 확인한다.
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
        None,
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
    assert!(is_autopay_recovered(active_chain().chain_id).unwrap());
    let err = reserve_as(FinanceOp::AutoApproval, 1).await.unwrap_err();
    assert_eq!(err, recovered_message());
    let _ = pay(1).await;
    assert_eq!(today_usdc(), units(4));
}

#[tokio::test]
async fn a_recount_is_saved_with_its_checkpoint_so_the_pause_ends_with_the_day() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-recount-saved");
    crate::wallet::fixture_wallet();
    let _ = pay(2).await;
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(is_autopay_recovered(active_chain().chain_id).unwrap());
    let saved = fs::read(&path).unwrap();
    assert_eq!(
        crate::integrity::check(&path, Some(&saved)).unwrap(),
        crate::integrity::Check::Verified
    );
    let file = storage::read_ledger(active_chain().chain_id, current_day()).unwrap();
    assert_eq!(file.recovered_day, Some(current_day()));
    // 다음 날에는 저장된 표지가 지난 날짜라 자동 승인이 다시 열린다.
    let tomorrow = storage::read_ledger(active_chain().chain_id, current_day() + 1).unwrap();
    assert_eq!(tomorrow.recovered_day, None);
    assert_eq!(today_usdc(), units(2));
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

#[cfg(unix)]
#[tokio::test]
async fn unreadable_ledger_with_old_mtime_cannot_bypass_checkpoint_or_reset_spend() {
    use std::os::unix::fs::PermissionsExt;
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-chmod");
    crate::wallet::fixture_wallet();
    let _ = pay(3).await;
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    // 수정 시각을 어제로 돌리고 읽기 권한을 없애도 기준점 불일치로 복구되며 0으로 초기화되지 않는다.
    let yesterday = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
    let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_modified(yesterday).unwrap();
    drop(f);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(storage::judge_spend(Some(Err(())), Some(current_day() - 1), current_day()).is_none());
    assert_eq!(today_usdc(), units(3));
    assert!(is_autopay_recovered(active_chain().chain_id).unwrap());
    let err = reserve_as(FinanceOp::AutoApproval, 1).await.unwrap_err();
    assert_eq!(err, recovered_message());
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
}

#[tokio::test]
async fn unrecorded_reservation_refund_after_recovery_does_not_reduce_other_spending() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-unrecorded-refund");
    crate::wallet::fixture_wallet();
    let _recorded = pay(3).await;
    // 내역에 기록되기 전 단계에서 예약만 잡고 장부가 지워진 상황.
    let unrecorded = reserve_as(FinanceOp::ManualSend, 2).await.unwrap();
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(!refund_reservation(&unrecorded).await.unwrap());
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
    let t = recover::totals(&rows, 6).unwrap();
    assert_eq!(t.usdc, units(7));
    assert_eq!(t.eth, U256::from(500_000_000_000_000_000u64));
    assert_eq!(t.auto_usdc, U256::ZERO);
    assert_eq!(t.refunded, vec!["d".to_string()]);
    let counted = &t.counted;
    assert!(counted.contains("a") && counted.contains("b") && counted.contains("c") && counted.contains("e"));
    assert!(!counted.contains("d"));
    assert!(recover::totals(&[row("x", "USDC", "abc", "signed", false)], 6).is_err());
    let clash = [
        row("y", "USDC", "1", "signed", false),
        row("y", "USDC", "9", "signed", false),
    ];
    assert!(recover::totals(&clash, 6).is_err());
}

#[test]
fn recount_restores_autopay_share_only_from_open_auto_reservations() {
    let auto = |id: &str, amount: &str, status: &str| HistoryEntry {
        auto: true,
        ..row(id, "USDC", amount, status, false)
    };
    let rows = [
        auto("a", "1", "signed"),
        auto("b", "2", "failed"),
        auto("c", "4", "refund_pending"),
        row("d", "USDC", "8", "signed", false),
    ];
    let t = recover::totals(&rows, 6).unwrap();
    assert_eq!(t.usdc, units(13));
    assert_eq!(t.auto_usdc, units(5));
    // 같은 예약의 사본끼리 자율 표지가 다르면 신뢰하지 않는다.
    let clash = [auto("x", "1", "signed"), row("x", "USDC", "1", "signed", false)];
    assert!(recover::totals(&clash, 6).is_err());
}

async fn reserve_auto(token: &str, n: u64, auto_daily: Option<U256>) -> Result<Reservation, String> {
    let owner = current_root_owner().unwrap();
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualSend).unwrap();
    reserve_spend(
        &permit,
        &owner,
        token,
        units(n),
        U256::MAX,
        units(100),
        6,
        auto_daily,
    )
    .await
}

fn auto_today() -> U256 {
    auto_spent_today(active_chain().chain_id, &current_root_owner().unwrap()).unwrap()
}

#[tokio::test]
async fn autopay_daily_cap_stops_slow_drip_and_only_autopay_refunds_restore_it() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-auto-drip");
    crate::wallet::fixture_wallet();
    let cap = Some(units(3));
    let first = reserve_auto("USDC", 1, cap).await.unwrap();
    assert!(first.auto);
    for _ in 0..2 {
        assert!(reserve_auto("USDC", 1, cap).await.unwrap().auto);
    }
    // 전역 하루 한도(100)가 남아도 자율 하루 한도(3)에서 먼저 사람 승인으로 넘긴다.
    let before = fs::read(storage::spend_path(active_chain().chain_id).unwrap()).unwrap();
    assert_eq!(
        reserve_auto("USDC", 1, cap).await.unwrap_err(),
        crate::session::NEEDS_PASSWORD
    );
    assert_eq!(
        fs::read(storage::spend_path(active_chain().chain_id).unwrap()).unwrap(),
        before
    );
    assert_eq!(
        reserve_auto("ETH", 1, cap).await.unwrap_err(),
        crate::session::NEEDS_PASSWORD
    );
    let manual = reserve_auto("USDC", 5, None).await.unwrap();
    assert!(!manual.auto);
    assert_eq!((today_usdc(), auto_today()), (units(8), units(3)));
    let view = serde_json::to_value(get_today_spend().unwrap()).unwrap();
    assert_eq!(view["auto_usdc"], "3.000000");

    // 수동 결제 환불은 자율 사용액을 그대로 두고, 자율 결제 환불만 자율 한도를 돌려준다.
    assert!(refund_reservation(&manual).await.unwrap());
    assert_eq!((today_usdc(), auto_today()), (units(3), units(3)));
    assert!(refund_reservation(&first).await.unwrap());
    assert_eq!((today_usdc(), auto_today()), (units(2), units(2)));
    assert!(reserve_auto("USDC", 1, cap).await.is_ok());
    assert_eq!(auto_today(), units(3));
}

#[tokio::test]
async fn recount_after_tampering_restores_the_autopay_share_from_history() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-auto-recount");
    crate::wallet::fixture_wallet();
    let from = current_root_owner().unwrap().to_string();
    let auto = reserve_auto("USDC", 2, Some(units(5))).await.unwrap();
    crate::history::log_signed(&from, "USDC", PAYEE, "2", "0x01", &auto).unwrap();
    let manual = reserve_auto("USDC", 3, None).await.unwrap();
    crate::history::log_signed(&from, "USDC", PAYEE, "3", "0x02", &manual).unwrap();
    let rows = crate::history::get_history(None).unwrap();
    assert!(rows.iter().any(|e| e.id == auto.id && e.auto));
    assert!(rows.iter().any(|e| e.id == manual.id && !e.auto));
    let path = storage::spend_path(active_chain().chain_id).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!((today_usdc(), auto_today()), (units(5), units(2)));
}

#[tokio::test]
async fn deleting_both_ledger_and_checkpoint_still_recounts_and_pauses_autopay() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-wipe-both");
    crate::wallet::fixture_wallet();
    let _ = pay(2).await;
    let _ = pay(3).await;
    let chain_id = active_chain().chain_id;
    let path = storage::spend_path(chain_id).unwrap();
    let acct = format!("file-head:v2:{}", crate::policy::chain_file_name(chain_id, "spend"));
    fs::remove_file(&path).unwrap();
    crate::secure_store::delete_legacy(&acct);
    crate::integrity::clear_cache();

    assert_eq!(today_usdc(), units(5));
    assert!(is_autopay_recovered(chain_id).unwrap());
    let err = reserve_as(FinanceOp::AutoApproval, 1).await.unwrap_err();
    assert_eq!(err, recovered_message());
}

#[tokio::test]
async fn forging_spend_file_and_v1_checkpoint_is_caught_by_hmac() {
    use sha2::{Digest, Sha256};
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("ledger-forge-hmac");
    crate::wallet::fixture_wallet();
    let _ = pay(4).await;
    let chain_id = active_chain().chain_id;
    let path = storage::spend_path(chain_id).unwrap();
    let acct = format!("file-head:v2:{}", crate::policy::chain_file_name(chain_id, "spend"));
    let forged = serde_json::json!({
        "v": 2,
        "by_owner": {}
    })
    .to_string();
    fs::write(&path, &forged).unwrap();
    let mut fake_v1 = vec![1u8, 1u8];
    fake_v1.extend_from_slice(&Sha256::digest(forged.as_bytes()));
    crate::secure_store::plant_legacy(&acct, &fake_v1);
    crate::integrity::clear_cache();

    assert_eq!(today_usdc(), units(4));
    assert!(is_autopay_recovered(chain_id).unwrap());
}
