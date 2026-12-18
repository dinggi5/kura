// x402 응답 캐시 상한·절약 기록 형식과 판매자(정규화 origin)별 빈도 한도.
// 캐시 파일은 MCP만 쓰고, 절약 기록은 GUI가 내역 화면 요약에만 읽는다.

use crate::HistoryEntry;
use serde::{Deserialize, Serialize};

pub const CACHE_DIR: &str = "cache";
/// 판매자가 더 길게 허락해도 하루를 넘겨 보관하지 않는다.
pub const CACHE_MAX_TTL_SECS: u64 = 24 * 3600;
pub const CACHE_ENTRY_MAX_BYTES: usize = 512 * 1024;
pub const CACHE_TOTAL_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const CACHE_MAX_ENTRIES: usize = 256;

/// 같은 판매자 origin에 1분 동안 허용하는 유료 결제 수.
pub const SELLER_PER_MIN: usize = 10;
pub const SELLER_WINDOW_SECS: u64 = 60;

/// 절약 기록 한 줄(`savings[-체인].jsonl`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavingEntry {
    pub ts: u64,
    /// 계정 0 소문자 주소.
    pub owner: String,
    /// 활성 계정 소문자 주소.
    pub from: String,
    /// 쿼리·인증정보를 지운 URL.
    pub url: String,
    pub origin: String,
    /// 원래 결제였던 USDC 십진 금액.
    pub amount: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pay_to: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
}

pub fn savings_file_name(chain_id: u64) -> String {
    let base = crate::chain_file_name(chain_id, "savings");
    format!("{}.jsonl", base.trim_end_matches(".json"))
}

/// 절약 기록 파일 상한. 넘으면 최근 7일만 남기고 다시 쓴다.
pub const SAVINGS_MAX_BYTES: u64 = 256 * 1024;
pub const SAVINGS_KEEP_SECS: u64 = 7 * 24 * 3600;

fn counts_as_paid(status: &str) -> bool {
    matches!(status, "signed" | "settled" | "settle_failed" | "unknown")
}

/// 최근 1분 동안 같은 정규화 origin으로 나간(또는 나갔을 수 있는) x402 결제 수.
pub fn seller_payments_within(entries: &[HistoryEntry], origin: &str, now: u64) -> usize {
    entries
        .iter()
        .filter(|e| {
            !origin.is_empty()
                && e.origin == origin
                && counts_as_paid(&e.status)
                // 시계가 뒤로 간 경우의 미래 기록도 막는 쪽으로 센다.
                && e.ts.saturating_add(SELLER_WINDOW_SECS) > now
        })
        .count()
}

pub fn seller_rate_exceeded(entries: &[HistoryEntry], origin: &str, now: u64) -> bool {
    seller_payments_within(entries, origin, now) >= SELLER_PER_MIN
}
