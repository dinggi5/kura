// 응답 캐시 절약 요약 — MCP가 쓰는 절약 기록에서 활성 소유자의 오늘·7일 합계와 최근 기록을 읽는다.
#![allow(dead_code)] // 커맨드 등록 전 호출자가 없다.

use crate::agent_spend::usdc_text;
use crate::policy::{savings_file_name, SavingEntry, SAVINGS_KEEP_SECS, SAVINGS_MAX_BYTES};
use alloy::primitives::U256;
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 화면에 보여 줄 최근 기록 수.
const RECENT_MAX: usize = 20;

#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct SavingsSummary {
    /// 오늘(UTC) 아낀 USDC.
    pub(crate) today: String,
    /// 최근 7일 아낀 USDC.
    pub(crate) total: String,
    /// 최근 7일 캐시 적중 수.
    pub(crate) count: usize,
    /// 최근 기록(새것 먼저).
    pub(crate) recent: Vec<SavingEntry>,
}

/// 파일 끝에서 상한만큼만 읽는다. 중간에서 시작했으면 잘린 첫 줄을 버린다.
pub(crate) fn read_tail(path: &Path, limit: u64) -> Vec<SavingEntry> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(limit);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.take(limit).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if start > 0 {
        lines.next();
    }
    lines
        .filter_map(|l| serde_json::from_str::<SavingEntry>(l.trim()).ok())
        .collect()
}

/// 활성 소유자 것만 모아 합계를 낸다(금액을 읽지 못한 줄은 뺀다).
pub(crate) fn summarize(
    entries: Vec<SavingEntry>,
    owner: &str,
    now: u64,
    decimals: u8,
) -> SavingsSummary {
    let today = now / 86_400;
    let mut mine: Vec<(SavingEntry, U256)> = entries
        .into_iter()
        .filter(|e| e.owner.eq_ignore_ascii_case(owner))
        .filter(|e| e.ts <= now && e.ts.saturating_add(SAVINGS_KEEP_SECS) > now)
        .filter_map(|e| {
            let v = crate::limits::parse_usdc_nonneg(&e.amount, decimals).ok()?;
            Some((e, v))
        })
        .collect();
    mine.sort_by_key(|(e, _)| std::cmp::Reverse(e.ts));
    let sum = |it: &mut dyn Iterator<Item = U256>| it.fold(U256::ZERO, |a, v| a.saturating_add(v));
    let day_total = sum(&mut mine
        .iter()
        .filter(|(e, _)| e.ts / 86_400 == today)
        .map(|(_, v)| *v));
    let all_total = sum(&mut mine.iter().map(|(_, v)| *v));
    SavingsSummary {
        today: usdc_text(day_total, decimals),
        total: usdc_text(all_total, decimals),
        count: mine.len(),
        recent: mine.into_iter().take(RECENT_MAX).map(|(e, _)| e).collect(),
    }
}

#[tauri::command]
pub(crate) fn get_savings() -> Result<SavingsSummary, String> {
    let owner = crate::wallet::identity::current_root_owner()?;
    let chain = crate::chain::active_chain();
    let path = crate::store::jigap_dir()?.join(savings_file_name(chain.chain_id));
    // 정리 직전의 파일도 읽도록 상한에 여유를 둔다.
    let entries = read_tail(&path, SAVINGS_MAX_BYTES * 2);
    Ok(summarize(
        entries,
        owner.as_str(),
        crate::store::now_secs(),
        chain.usdc_decimals,
    ))
}

#[cfg(test)]
#[path = "savings_tests.rs"]
mod tests;
