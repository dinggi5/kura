// 온체인 결말 확인·상태 전이·한도 환불 판정 단위 테스트.

use super::*;

const HASH: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";

fn rec(ts: u64, status: &str, detail: &str) -> HistoryEntry {
    HistoryEntry {
        ts,
        token: "USDC".into(),
        to: "0xabc".into(),
        amount: "1".into(),
        status: status.into(),
        detail: detail.into(),
        ..Default::default()
    }
}

// 상태·경과 시간·확인 여부에 따른 온체인 질의 대상 선별을 검증한다.
#[test]
fn what_to_ask() {
    let now = 1_000_000;
    let h: B256 = HASH.parse().unwrap();
    assert_eq!(
        ask_for(&rec(now - 20, "sent", HASH), now),
        Some(Ask::Receipt(h))
    );
    assert_eq!(
        ask_for(&rec(now - 20, "unknown", HASH), now),
        Some(Ask::Receipt(h))
    );
    assert_eq!(ask_for(&rec(now - 5, "sent", HASH), now), None);
    let expired = now - SIGN_VALID_SECS - SIGN_EXPIRY_MARGIN_SECS - 1;
    assert_eq!(
        ask_for(&rec(expired, "signed", HASH), now),
        Some(Ask::AuthUsed(h))
    );
    assert_eq!(ask_for(&rec(expired + 2, "signed", HASH), now), None);
    for st in ["settle_failed", "settled"] {
        assert_eq!(
            ask_for(&rec(expired, st, HASH), now),
            Some(Ask::AuthUsed(h)),
            "{st}"
        );
    }
    let mut done = rec(now - 20, "sent", HASH);
    done.checked = true;
    assert_eq!(ask_for(&done, now), None);
    assert_eq!(
        ask_for(&rec(now - LOOKBACK_SECS - 1, "sent", HASH), now),
        None
    );
    assert_eq!(ask_for(&rec(now - 20, "sent", "사유"), now), None);
    for s in ["blocked", "failed", "received", "reverted", "expired"] {
        assert_eq!(ask_for(&rec(now - 20_000, s, HASH), now), None, "{s}");
    }
    assert_eq!(ask_for(&rec(now + 60, "sent", HASH), now), None);
}

// 서명 만료 판정이 온체인 블록 시각 기준인지 검증한다.
#[test]
fn expiry_judged_by_chain_time() {
    let e = rec(1_000, "signed", HASH);
    let d = 1_000 + SIGN_VALID_SECS + SIGN_EXPIRY_MARGIN_SECS;
    assert!(!auth_settled_by(d, &e));
    assert!(!auth_settled_by(d - 100, &e));
    assert!(auth_settled_by(d + 1, &e));
}

// 회차별 오프셋 회전으로 모든 후보가 순회되는지 검증한다.
#[test]
fn rotation_reaches_every_candidate() {
    let list: Vec<u32> = (0..30).collect();
    let mut seen = std::collections::HashSet::new();
    for t in 0..3 {
        for x in rotate_take(list.clone(), t * 12, 12) {
            seen.insert(x);
        }
    }
    assert_eq!(seen.len(), 30);
    assert_eq!(
        rotate_take(list.clone(), 0, 12),
        (0..12).collect::<Vec<_>>()
    );
    assert_eq!(rotate_take(Vec::<u32>::new(), 5, 12), Vec::<u32>::new());
}

// 허용된 상태 전이만 1회 적용되고 환불 여부와 settle_tx 정리가 올바른지 검증한다.
#[test]
fn verdicts_change_only_expected_states() {
    let mut e = rec(0, "unknown", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::Mined), (true, false));
    assert_eq!((e.status.as_str(), e.checked), ("sent", true));
    assert_eq!(apply_verdict(&mut e, Verdict::Reverted), (false, false));

    let mut e = rec(0, "sent", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::Reverted), (true, true));
    assert_eq!(e.status, "reverted");

    let mut e = rec(0, "signed", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::AuthUsed), (true, false));
    assert_eq!(e.status, "settled");
    let mut e = rec(0, "signed", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::AuthExpired), (true, true));
    assert_eq!(e.status, "expired");

    let mut e = rec(0, "settle_failed", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::AuthUsed), (true, false));
    assert_eq!(e.status, "settled");
    let mut e = rec(0, "settle_failed", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::AuthExpired), (true, true));
    assert_eq!(e.status, "expired");

    // settled 상태에서 온체인 미사용 확정 시 만료로 전환하고 외부 정산 해시를 지운다.
    let mut e = rec(0, "settled", HASH);
    e.settle_tx = "0xfake".into();
    assert_eq!(apply_verdict(&mut e, Verdict::AuthExpired), (true, true));
    assert_eq!((e.status.as_str(), e.settle_tx.as_str()), ("expired", ""));
    let mut e = rec(0, "settled", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::AuthUsed), (true, false));
    assert!(e.checked && e.status == "settled");
    let mut e = rec(0, "signed", HASH);
    assert_eq!(apply_verdict(&mut e, Verdict::Mined), (false, false));
}

// 당일 미지출 확정 내역만 환불 대상이 되고 키 생성이 올바른지 검증한다.
#[test]
fn refund_due_only_for_confirmed_unpaid_today() {
    let now = 20_000 * 86_400 + 43_200;
    let mut e = rec(now - 60, "reverted", HASH);
    assert_eq!(refund_due(&e, now), None);
    e.checked = true;
    assert_eq!(refund_due(&e, now), Some(20_000));
    e.status = "expired".into();
    assert_eq!(refund_due(&e, now), Some(20_000));
    for s in ["sent", "settled", "unknown", "failed"] {
        e.status = s.into();
        assert_eq!(refund_due(&e, now), None, "{s}");
    }
    e.status = "reverted".into();
    e.ts = now - 86_400;
    assert_eq!(refund_due(&e, now), None);
    assert_eq!(refund_key(&e), format!("{}:{HASH}", e.ts));
    e.id = "abc".into();
    assert_eq!(refund_key(&e), "abc");
}

// 예약일이 기록된 경우 자정 경계에서도 예약일 기준으로 환불 여부를 판정한다.
#[test]
fn refund_uses_reserved_day_when_recorded() {
    let day = 20_000u64;
    let recorded = (day + 1) * 86_400 + 360;
    let mut e = rec(recorded, "reverted", HASH);
    e.checked = true;
    assert_eq!(refund_due(&e, recorded + 60), Some(day + 1));
    e.reserved_day = day;
    assert_eq!(refund_due(&e, recorded + 60), None);
    e.reserved_day = day + 1;
    assert_eq!(refund_due(&e, recorded + 60), Some(day + 1));
}

// 구 내역 환불일 추정이 당일이며 자정 5분 이후일 때만 허용되는지 검증한다.
#[test]
fn refund_only_same_day_away_from_midnight() {
    let day = 20_000u64;
    let noon = day * 86_400 + 43_200;
    assert_eq!(refund_day(noon, noon + 60), Some(day));
    assert_eq!(refund_day(noon, noon + 86_400), None);
    let just_after_midnight = day * 86_400 + 100;
    assert_eq!(
        refund_day(just_after_midnight, just_after_midnight + 10),
        None
    );
}

#[tokio::test]
async fn refund_pass_uses_scan_owner_even_after_seed_change() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    use crate::limits::{ledger, reserve_spend};
    use crate::wallet::identity::current_root_owner;
    use alloy::primitives::U256;

    let _serial = TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("confirm-cross-seed");
    let mut wallet = crate::wallet::fixture_wallet();
    let accounts = wallet.accounts();
    let a = current_root_owner().unwrap();
    let now = now_secs();
    let today = now / 86_400;
    let amount = U256::from(1_000_000);
    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualSend).unwrap();
    let _a = reserve_spend(&permit, &a, "USDC", amount, amount, amount, 6)
        .await
        .unwrap();
    let mut entry = rec(now, "reverted", HASH);
    entry.from = wallet.address.clone();
    entry.checked = true;
    entry.reserved_day = today;
    entry.id = "a".into();
    entry.spend_owner = Some(a.to_string());
    let mut legacy = entry.clone();
    legacy.id = "legacy".into();
    legacy.from.clear();
    crate::store::write_json(
        dir.0.join(crate::chain::chain_file("history")),
        &[entry, legacy],
    )
    .unwrap();

    wallet.address = "0x1111111111111111111111111111111111111111".into();
    crate::store::write_json(dir.0.join("wallet.enc"), &wallet).unwrap();
    let b = current_root_owner().unwrap();
    let _b = reserve_spend(&permit, &b, "USDC", amount, amount, amount, 6)
        .await
        .unwrap();
    drop(permit);
    assert_eq!(refund_pass(&a, &accounts, now).await, 1);
    assert_eq!(refund_pass(&a, &accounts, now).await, 0);
    assert_eq!(refund_pass(&b, &wallet.accounts(), now).await, 0);
    let raw = std::fs::read_to_string(dir.0.join(crate::chain::chain_file("spend"))).unwrap();
    let ledger = ledger::parse_spend_file(&raw, today).unwrap();
    assert_eq!(
        ledger::effective_today_totals(&ledger, &a, today)
            .unwrap()
            .0,
        U256::ZERO
    );
    assert_eq!(
        ledger::effective_today_totals(&ledger, &b, today)
            .unwrap()
            .0,
        amount
    );
}

#[tokio::test]
async fn only_verified_reservations_refund_after_legacy_ledger_conversion() {
    use crate::finance::{FinanceOp, FINANCE_GATE, TEST_GATE};
    use crate::history::{apply_confirmation, log_pending, log_signed, read_account_history};
    use crate::limits::{ledger, reserve_spend};
    use crate::store::write_json;
    use alloy::primitives::U256;
    use std::fs;

    let _serial = TEST_GATE.lock().await;
    let dir = crate::store::test_dir::use_temp("confirm-legacy");
    let wallet = crate::wallet::fixture_wallet();
    crate::wallet::add_account("pw".into()).unwrap();
    let (owner, signer) = crate::wallet::unlock_signer("pw").unwrap();
    let accounts = crate::wallet::read_encrypted().unwrap().accounts();
    let sender = signer.address().to_string();
    assert!(!sender.eq_ignore_ascii_case(owner.as_str()));
    let now = now_secs();
    let day = now / 86_400;
    let spend = dir.0.join(crate::chain::chain_file("spend"));
    let history = dir.0.join(crate::chain::chain_file("history"));
    write_json(
        spend.clone(),
        &serde_json::json!({"day":day,"usdc":"5000000","eth":"0","refunded":["old"]}),
    )
    .unwrap();
    let old = HistoryEntry {
        id: "old".into(),
        from: wallet.address,
        checked: true,
        reserved_day: day,
        ..rec(now, "expired", HASH)
    };
    let pending = HistoryEntry {
        id: "legacy-pending".into(),
        checked: false,
        status: "unknown".into(),
        ..old.clone()
    };
    let invalid = HistoryEntry {
        id: "invalid".into(),
        spend_owner: Some("bad".into()),
        ..old.clone()
    };
    let foreign = HistoryEntry {
        id: "foreign".into(),
        spend_owner: Some("0x1111111111111111111111111111111111111111".into()),
        ..old.clone()
    };
    write_json(history, &[old, pending.clone(), invalid, foreign]).unwrap();

    let permit = FINANCE_GATE.try_enter(FinanceOp::ManualSend).unwrap();
    let reserve = |units: u64| {
        reserve_spend(
            &permit,
            &owner,
            "USDC",
            U256::from(units * 1_000_000),
            U256::MAX,
            U256::MAX,
            6,
        )
    };
    let retained = reserve(3).await.unwrap();
    let refundable = reserve(1).await.unwrap();
    log_pending("USDC", "0xabc", "3", HASH, &retained).unwrap();
    let id = log_signed("USDC", "0xabc", "1", HASH, &refundable).unwrap();
    drop(permit);

    let reload = || ledger::parse_spend_file(&fs::read_to_string(&spend).unwrap(), day).unwrap();
    let before = reload();
    assert_eq!(before.legacy_floor.as_ref().unwrap().usdc, "5000000");
    assert_eq!(before.by_owner[owner.as_str()].usdc, "4000000");
    assert!(before.by_owner[owner.as_str()].refunded.is_empty());
    assert!(apply_confirmation(0, &pending, Verdict::Reverted).unwrap());
    assert_eq!(refund_pass(&owner, &accounts, now).await, 0);
    assert_eq!(reload(), before);

    let rows = read_account_history(1);
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.from, sender);
        assert_eq!(row.spend_owner.as_deref(), Some(owner.as_str()));
        assert_eq!(row.reserved_day, day);
    }
    let signed = rows.iter().find(|e| e.id == id).unwrap();
    assert!(apply_confirmation(1, signed, Verdict::AuthExpired).unwrap());
    assert_eq!(refund_pass(&owner, &accounts, now).await, 1);
    let after = reload();
    assert_eq!(after.legacy_floor, before.legacy_floor);
    assert_eq!(after.by_owner[owner.as_str()].usdc, "3000000");
    assert_eq!(after.by_owner[owner.as_str()].refunded, [id]);
    for _ in 0..2 {
        let wallet = crate::wallet::read_encrypted().unwrap();
        assert_eq!(refund_pass(&owner, &wallet.accounts(), now).await, 0);
        assert_eq!(reload(), after);
    }
}
