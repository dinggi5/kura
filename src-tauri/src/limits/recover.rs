// 기준점과 어긋난 사용액 장부를 내역의 예약 표지로 다시 세운다.
use super::ledger::{OwnerSpend, SpendFileV2};
use crate::history::HistoryEntry;
use alloy::primitives::U256;
use std::collections::{BTreeMap, HashSet};

/// 아직 한도에 남아 있어야 하는 예약인지 판정한다. 미지출 확정 건도 환불 확인이 따로 돌려주므로 센다.
fn still_reserved(e: &HistoryEntry) -> bool {
    crate::policy::is_active_payment_status(&e.status)
        || e.status == "refund_pending"
        || (e.checked && matches!(e.status.as_str(), "reverted" | "expired" | "canceled"))
}

fn amount(e: &HistoryEntry, usdc_decimals: u8) -> Result<(bool, U256), ()> {
    match e.token.as_str() {
        "USDC" => super::parse_usdc_nonneg(&e.amount, usdc_decimals)
            .map(|v| (true, v))
            .map_err(|_| ()),
        "ETH" => super::parse_eth_nonneg(&e.amount)
            .map(|v| (false, v))
            .map_err(|_| ()),
        _ => Err(()),
    }
}

/// 같은 예약 id 의 사본 중 하나라도 아직 남아 있으면 센다.
/// 반환: `(usdc, eth, 이미 환불된 id 목록, 합계에 포함된 예약 id 집합)`.
pub(super) fn totals(
    rows: &[HistoryEntry],
    usdc_decimals: u8,
) -> Result<(U256, U256, Vec<String>, HashSet<String>), ()> {
    let mut by_id = BTreeMap::<&str, (bool, U256, bool)>::new();
    for e in rows {
        let (is_usdc, value) = amount(e, usdc_decimals)?;
        let keep = still_reserved(e);
        let slot = by_id.entry(&e.id).or_insert((is_usdc, value, keep));
        if (slot.0, slot.1) != (is_usdc, value) {
            return Err(());
        }
        slot.2 |= keep;
    }
    let (mut usdc, mut eth) = (U256::ZERO, U256::ZERO);
    let (mut refunded, mut counted) = (Vec::new(), HashSet::new());
    for (id, (is_usdc, value, keep)) in by_id {
        if !keep {
            refunded.push(id.to_string());
        } else {
            counted.insert(id.to_string());
            if is_usdc {
                usdc = usdc.checked_add(value).ok_or(())?;
            } else {
                eth = eth.checked_add(value).ok_or(())?;
            }
        }
    }
    Ok((usdc, eth, refunded, counted))
}

pub(super) fn rebuild(chain_id: u64, today: u64) -> Result<(SpendFileV2, HashSet<String>), ()> {
    let chain = crate::chain::chain_by_id(chain_id).ok_or(())?;
    let owner = crate::wallet::identity::current_root_owner().map_err(|_| ())?;
    let rows = crate::history::reserved::reserved_on(chain_id, &owner, today)?;
    let (usdc, eth, refunded, counted) = totals(&rows, chain.usdc_decimals)?;
    let mut by_owner = BTreeMap::new();
    by_owner.insert(
        owner.to_string(),
        OwnerSpend {
            day: today,
            usdc: usdc.to_string(),
            eth: eth.to_string(),
            refunded,
        },
    );
    Ok((
        SpendFileV2 {
            v: 2,
            by_owner,
            legacy_floor: None,
            recovered_day: Some(today),
        },
        counted,
    ))
}
