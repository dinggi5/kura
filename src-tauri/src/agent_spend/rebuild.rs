// «새로 시작» 뒤 AI 예산 사용액을 0이 아니라 내역의 위임장 표지로 다시 센다.
use super::ledger::{add_to, Charge, Usage, STATE_SPENT};
use super::Clock;
use crate::history::HistoryEntry;
use crate::policy::{is_active_payment_status, WalletOwner};
use alloy::primitives::U256;
use std::collections::BTreeMap;

/// 같은 id 사본(본 파일·보관 파일)이 겹치면 체인 확인이 끝난 사본, 그다음 비활성 결말을 우선한다.
fn prefer_copy(prev: &HistoryEntry, next: &HistoryEntry) -> bool {
    if next.checked != prev.checked {
        return next.checked;
    }
    !is_active_payment_status(&next.status) && is_active_payment_status(&prev.status)
}

/// 위임장 판 id 로 줄기를 찾아 줄기별 전체·일별 사용액과 미확정 링크를 모은다.
pub(super) fn usage_by_stem(
    rows: &[HistoryEntry],
    members: &BTreeMap<String, Vec<String>>,
    usdc_decimals: u8,
    clock: Clock,
) -> Result<BTreeMap<String, Usage>, String> {
    let stem_of = |mandate: &str| {
        members
            .iter()
            .find(|(_, ids)| ids.iter().any(|id| id == mandate))
            .map(|(stem, _)| stem.clone())
    };
    let mut merged = BTreeMap::<&str, &HistoryEntry>::new();
    for e in rows {
        if e.id.is_empty() {
            continue;
        }
        match merged.get(&e.id.as_str()) {
            None => {
                merged.insert(&e.id, e);
            }
            Some(prev) if prefer_copy(prev, e) => {
                merged.insert(&e.id, e);
            }
            Some(_) => {}
        }
    }
    let mut out = BTreeMap::<String, Usage>::new();
    for e in merged.into_values() {
        if e.mandate.is_empty() || e.token != "USDC" || !is_active_payment_status(&e.status) {
            continue;
        }
        let Some(stem) = stem_of(&e.mandate) else {
            continue;
        };
        let amount = crate::limits::parse_usdc_nonneg(&e.amount, usdc_decimals)?;
        if amount == U256::ZERO {
            continue;
        }
        let raw_day = if e.reserved_day != 0 {
            e.reserved_day
        } else {
            e.ts / 86_400
        };
        // 미래 일자 기록이 남아 있어도 복구 직후 다시 시계 역전으로 잠기지 않도록 오늘로 당긴다.
        let day = raw_day.min(clock.today);
        let usage = out.entry(stem).or_insert_with(|| Usage {
            total: "0".into(),
            ..Default::default()
        });
        add_to(&mut usage.total, amount)?;
        add_to(usage.by_day.entry(day).or_insert_with(|| "0".into()), amount)?;
        // 아직 온체인 확인이 끝나지 않은 결제는 추후 미지출 확정 시 자동 환불되도록 링크를 남긴다.
        let link = e.detail.trim().to_ascii_lowercase();
        if !e.checked && !link.is_empty() {
            usage.charges.insert(
                e.id.clone(),
                Charge {
                    amount: amount.to_string(),
                    day,
                    state: STATE_SPENT.into(),
                    link,
                    at: e.ts.min(clock.now),
                },
            );
        }
    }
    Ok(out)
}

/// 이미 확인한 위임장 줄기 목록과 내역으로 줄기 사용액을 모은다. 내역을 읽지 못하면 `Err`.
pub(super) fn from_history_with_members(
    chain_id: u64,
    owner: &WalletOwner,
    members: &BTreeMap<String, Vec<String>>,
    clock: Clock,
) -> Result<BTreeMap<String, Usage>, String> {
    let chain = crate::chain::chain_by_id(chain_id).ok_or_else(super::damaged)?;
    let rows =
        crate::history::reserved::reserved_by(chain_id, owner).map_err(|_| super::damaged())?;
    usage_by_stem(&rows, members, chain.usdc_decimals, clock)
}
