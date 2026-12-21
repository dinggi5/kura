// «새로 시작» 뒤 AI 예산 사용액을 0이 아니라 내역의 위임장 표지로 다시 센다.
use super::ledger::{add_to, Usage};
use crate::history::HistoryEntry;
use crate::policy::WalletOwner;
use alloy::primitives::U256;
use std::collections::BTreeMap;

/// 위임장 판 id 로 줄기를 찾아 줄기별 전체·일별 사용액을 모은다. 나간 것으로 보이는 결제만 센다.
pub(super) fn usage_by_stem(
    rows: &[HistoryEntry],
    members: &BTreeMap<String, Vec<String>>,
    usdc_decimals: u8,
) -> Result<BTreeMap<String, Usage>, String> {
    let stem_of = |mandate: &str| {
        members
            .iter()
            .find(|(_, ids)| ids.iter().any(|id| id == mandate))
            .map(|(stem, _)| stem.clone())
    };
    let mut seen = BTreeMap::<&str, ()>::new();
    let mut out = BTreeMap::<String, Usage>::new();
    for e in rows {
        if e.mandate.is_empty()
            || e.token != "USDC"
            || !crate::policy::is_active_payment_status(&e.status)
            || seen.insert(&e.id, ()).is_some()
        {
            continue;
        }
        let Some(stem) = stem_of(&e.mandate) else {
            continue;
        };
        let amount = crate::limits::parse_usdc_nonneg(&e.amount, usdc_decimals)?;
        if amount == U256::ZERO {
            continue;
        }
        let day = if e.reserved_day != 0 {
            e.reserved_day
        } else {
            e.ts / 86_400
        };
        let usage = out.entry(stem).or_insert_with(|| Usage {
            total: "0".into(),
            ..Default::default()
        });
        add_to(&mut usage.total, amount)?;
        add_to(usage.by_day.entry(day).or_insert_with(|| "0".into()), amount)?;
    }
    Ok(out)
}

/// 현재 지갑의 줄기 사용액을 내역에서 모은다. 등록부나 내역을 읽지 못하면 `Err`.
pub(super) fn from_history(
    chain_id: u64,
    owner: &WalletOwner,
) -> Result<BTreeMap<String, Usage>, String> {
    let chain = crate::chain::chain_by_id(chain_id).ok_or_else(super::damaged)?;
    let members = crate::agents::stem_members(chain_id, owner)?;
    let rows = crate::history::reserved::reserved_by(chain_id, owner).map_err(|_| super::damaged())?;
    usage_by_stem(&rows, &members, chain.usdc_decimals)
}
