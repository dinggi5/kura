// 미지출 확정·환불 대기 내역의 한도 장부 환불 처리.

use super::Verdict;
use crate::finance::FINANCE_GATE;
use crate::history::HistoryEntry;

/// 예약일이 기록되지 않은 구 내역의 환불 대상 UTC 일을 보수적으로 추정한다.
/// 기록 시각이 오늘이고 자정 직후 5분 이내가 아닐 때만 예약일과 동일하다고 본다.
pub(super) fn refund_day(ts: u64, now: u64) -> Option<u64> {
    let day = ts / 86_400;
    (day == now / 86_400 && ts.saturating_sub(300) / 86_400 == day).then_some(day)
}

/// 내역 항목의 환불 중복 방지 키(고유 ID, 구 내역은 시각·상세 조합).
pub(super) fn refund_key(e: &HistoryEntry) -> String {
    if e.id.is_empty() {
        format!("{}:{}", e.ts, e.detail)
    } else {
        e.id.clone()
    }
}

/// 미지출이 확정됐거나 즉시 환불에 실패한 당일 내역이면 환불 대상 UTC 일을 반환한다.
pub(super) fn refund_due(e: &HistoryEntry, now: u64) -> Option<u64> {
    let eligible = (e.checked && matches!(e.status.as_str(), "reverted" | "expired" | "canceled"))
        || (!e.checked && e.status == "refund_pending");
    eligible
        .then(|| {
            // 예약일이 기록돼 있으면 해당 날이 오늘일 때만 환불한다.
            if e.reserved_day != 0 {
                (e.reserved_day == now / 86_400).then_some(e.reserved_day)
            } else {
                refund_day(e.ts, now)
            }
        })
        .flatten()
}

/// 미지출 확정·환불 대기 내역의 한도를 예약 ID당 1회만 환불한다(`limits::refund_once`).
/// 즉시 환불 저장에 실패한 `refund_pending` 항목은 환불이 저장된 뒤에만 `failed`로 확정한다.
pub(super) async fn refund_pass(
    root_owner: &crate::policy::WalletOwner,
    accounts: &[crate::policy::Account],
    now: u64,
) -> usize {
    let mut n = 0;
    let epoch = FINANCE_GATE.policy_epoch();
    let stopped = || FINANCE_GATE.seal_blocked() || FINANCE_GATE.policy_epoch() != epoch;
    for a in accounts {
        for e in crate::history::read_account_history(a.index) {
            if stopped() {
                return n;
            }
            // 구버전 사용액은 당일 공통 한도에만 반영되어 소유자별 환불 대상이 아니다.
            let owner = e
                .spend_owner
                .as_deref()
                .and_then(|raw| crate::policy::WalletOwner::parse(raw).ok());
            if owner.as_ref() != Some(root_owner) {
                continue;
            }
            if e.from.is_empty() || !e.from.eq_ignore_ascii_case(&a.address) {
                continue;
            }
            if !e.checked && e.status == "refund_pending" {
                let Some(day) = refund_due(&e, now) else {
                    if let Ok(true) =
                        crate::history::apply_confirmation(a.index, &e, Verdict::Refunded)
                    {
                        n += 1;
                    }
                    continue;
                };
                let Some(value) = refund_value(&e) else {
                    continue;
                };
                let reservation = make_reservation(root_owner, &e, day, value);
                match crate::limits::refund_once(&reservation, Some(epoch)).await {
                    Ok(applied) => {
                        let settled =
                            crate::history::apply_confirmation(a.index, &e, Verdict::Refunded)
                                .unwrap_or(false);
                        if applied || settled {
                            n += 1;
                        }
                    }
                    Err(_) if stopped() => return n,
                    Err(_) => {}
                }
                continue;
            }
            let (Some(day), Some(value)) = (refund_due(&e, now), refund_value(&e)) else {
                continue;
            };
            let reservation = make_reservation(root_owner, &e, day, value);
            match crate::limits::refund_once(&reservation, Some(epoch)).await {
                Ok(true) => n += 1,
                Ok(false) => {}
                Err(_) if stopped() => return n,
                Err(_) => {}
            }
        }
    }
    n
}

fn make_reservation(
    root_owner: &crate::policy::WalletOwner,
    e: &HistoryEntry,
    day: u64,
    amount: alloy::primitives::U256,
) -> crate::limits::ledger::Reservation {
    crate::limits::ledger::Reservation {
        chain_id: crate::chain::active_chain().chain_id,
        owner: root_owner.clone(),
        is_usdc: e.token == "USDC",
        amount,
        day,
        id: refund_key(e),
        auto: e.auto,
    }
}

fn refund_value(e: &HistoryEntry) -> Option<alloy::primitives::U256> {
    if !matches!(e.token.as_str(), "ETH" | "USDC") {
        return None;
    }
    if e.token == "ETH" {
        crate::limits::parse_eth_nonneg(&e.amount).ok()
    } else {
        crate::limits::parse_usdc_nonneg(&e.amount, crate::chain::active_chain().usdc_decimals).ok()
    }
}
