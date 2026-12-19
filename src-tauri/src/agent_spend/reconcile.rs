// 미지출 확정 반영 — 내역의 온체인 결말과 승인 시도 기록으로 남은 예약을 1회만 정리한다.

use super::ledger::{OwnerAgentSpend, STATE_RESERVED, STATE_SPENT};
use std::collections::HashSet;

/// 예약 뒤 결말을 적지 못한 채 이만큼 지나면 승인 시도 기록으로 정리한다(초).
pub(crate) const STALE_RESERVED_SECS: u64 = 15 * 60;

/// 승인 시도 기록에서 읽은 결말.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttemptHint {
    /// 아직 모르거나 기록을 읽지 못했다(그대로 둔다).
    Unknown,
    /// 확실히 나가지 않았다.
    NotSent,
    /// 나갔거나 나갔을 수 있다(nonce 또는 거래 해시).
    Sent(String),
}

/// 미지출 확정 링크(소문자)와 시도 기록 결말로 장부를 고친다. 바뀌었으면 true.
pub(crate) fn apply(
    o: &mut OwnerAgentSpend,
    today: u64,
    now: u64,
    unspent: &HashSet<String>,
    attempt: impl Fn(&str) -> AttemptHint,
) -> Result<bool, String> {
    let mut changed = false;
    for (id, c) in o.open_charges(today) {
        if c.state == STATE_SPENT && !c.link.is_empty() && unspent.contains(&c.link) {
            changed |= o.refund(&id)?;
        } else if c.state == STATE_RESERVED && now.saturating_sub(c.at) > STALE_RESERVED_SECS {
            match attempt(&id) {
                AttemptHint::NotSent => changed |= o.refund(&id)?,
                AttemptHint::Sent(link) => changed |= o.mark_spent(&id, &link),
                AttemptHint::Unknown => {}
            }
        }
    }
    Ok(changed)
}

/// 확인할 링크가 있을 때만 내역을 읽는다.
pub(crate) fn needs_history(o: &OwnerAgentSpend, today: u64) -> bool {
    o.open_charges(today)
        .values()
        .any(|c| c.state == STATE_SPENT && !c.link.is_empty())
}

/// 활성 체인의 모든 계정 내역에서 온체인으로 미지출이 확정된 nonce·거래 해시를 모은다.
pub(crate) fn unspent_links() -> HashSet<String> {
    let Ok(wallet) = crate::wallet::read_encrypted() else {
        return HashSet::new();
    };
    wallet
        .accounts()
        .iter()
        .flat_map(|a| crate::history::read_account_history(a.index))
        .filter(|e| e.checked && matches!(e.status.as_str(), "reverted" | "expired" | "canceled"))
        .map(|e| e.detail.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect()
}

/// 승인 시도 기록을 결말로 바꾼다.
pub(crate) fn attempt_hint(id: &str) -> AttemptHint {
    let Ok(dir) = crate::store::jigap_dir() else {
        return AttemptHint::Unknown;
    };
    match crate::policy::read_attempt_at(&dir, id) {
        Ok(Some(rec)) => hint_from(&rec),
        _ => AttemptHint::Unknown,
    }
}

pub(crate) fn hint_from(rec: &crate::policy::AttemptRecord) -> AttemptHint {
    use crate::policy::{ATTEMPT_DONE, ATTEMPT_FAILED, ATTEMPT_HANDED, ATTEMPT_UNKNOWN};
    let link = || {
        rec.x402
            .as_ref()
            .and_then(|v| v.pointer("/authorization/nonce"))
            .and_then(|v| v.as_str())
            .map_or_else(|| rec.tx_hash.clone(), str::to_string)
    };
    match rec.state.as_str() {
        ATTEMPT_FAILED | ATTEMPT_HANDED => AttemptHint::NotSent,
        ATTEMPT_UNKNOWN => AttemptHint::Sent(link()),
        ATTEMPT_DONE => match rec.status.as_str() {
            "approved" | "unknown" => AttemptHint::Sent(link()),
            "rejected" | "failed" => AttemptHint::NotSent,
            _ => AttemptHint::Unknown,
        },
        _ => AttemptHint::Unknown,
    }
}
