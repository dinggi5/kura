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

/// 내역에서 다시 센 당일 사용액.
#[derive(Debug, Default)]
pub(super) struct Totals {
    pub usdc: U256,
    pub eth: U256,
    /// `usdc` 중 세션 자율 승인 예약분.
    pub auto_usdc: U256,
    /// 이미 환불된 예약 id.
    pub refunded: Vec<String>,
    /// 합계에 포함된 예약 id.
    pub counted: HashSet<String>,
}

/// 같은 예약 id 의 사본 중 하나라도 아직 남아 있으면 센다.
pub(super) fn totals(rows: &[HistoryEntry], usdc_decimals: u8) -> Result<Totals, ()> {
    let mut by_id = BTreeMap::<&str, (bool, U256, bool, bool)>::new();
    for e in rows {
        let (is_usdc, value) = amount(e, usdc_decimals)?;
        let keep = still_reserved(e);
        let slot = by_id
            .entry(&e.id)
            .or_insert((is_usdc, value, keep, e.auto));
        if (slot.0, slot.1, slot.3) != (is_usdc, value, e.auto) {
            return Err(());
        }
        slot.2 |= keep;
    }
    let mut out = Totals::default();
    for (id, (is_usdc, value, keep, auto)) in by_id {
        if !keep {
            out.refunded.push(id.to_string());
            continue;
        }
        out.counted.insert(id.to_string());
        if is_usdc {
            out.usdc = out.usdc.checked_add(value).ok_or(())?;
            if auto {
                out.auto_usdc = out.auto_usdc.checked_add(value).ok_or(())?;
            }
        } else {
            out.eth = out.eth.checked_add(value).ok_or(())?;
        }
    }
    Ok(out)
}

pub(super) fn rebuild(chain_id: u64, today: u64) -> Result<(SpendFileV2, HashSet<String>), ()> {
    let chain = crate::chain::chain_by_id(chain_id).ok_or(())?;
    let owner = crate::wallet::identity::current_root_owner().map_err(|_| ())?;
    let rows = crate::history::reserved::reserved_on(chain_id, &owner, today)?;
    let t = totals(&rows, chain.usdc_decimals)?;
    let mut by_owner = BTreeMap::new();
    by_owner.insert(
        owner.to_string(),
        OwnerSpend {
            day: today,
            usdc: t.usdc.to_string(),
            eth: t.eth.to_string(),
            refunded: t.refunded,
            auto_usdc: t.auto_usdc.to_string(),
        },
    );
    Ok((
        SpendFileV2 {
            v: 2,
            by_owner,
            legacy_floor: None,
            recovered_day: Some(today),
        },
        t.counted,
    ))
}
