// 단시간 중복 결제 감지 — 메모리 캐시·보관 파일 창 검사·승인 창 조회 커맨드.

use super::archive::{
    archive_tail, archive_tail_checked, read_history_at, read_history_checked, HistoryRead,
};
use super::{history_path, HistoryEntry};
use crate::store::now_secs;
use std::fs;

/// 자율 결제를 사람 승인으로 전환하는 중복 감지 시간 창(초).
pub(super) const REPEAT_WINDOW_SECS: u64 = 600;

/// 최근 결제 시도 메모리 캐시 `(chain_id, entry)` (10분 창).
/// 디스크 기록이 실패해도 같은 프로세스의 자율 결제 중복 검사가 방금 나간 결제를 감지하게 한다.
static RECENT_PAID: std::sync::Mutex<Vec<(u64, HistoryEntry)>> = std::sync::Mutex::new(Vec::new());

pub(super) fn remember_recent(entry: &HistoryEntry) {
    if !counts_as_paid(&entry.status) {
        return;
    }
    let chain = crate::chain::active_chain().chain_id;
    let mut list = RECENT_PAID.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_secs();
    list.retain(|(_, e)| now.saturating_sub(e.ts) <= REPEAT_WINDOW_SECS);
    list.push((chain, entry.clone()));
}

/// 선기록한 "unknown" 항목의 메모리 사본을 최종 상태로 갱신한다(미전송이면 제거).
pub(super) fn settle_recent(id: &str, status: &str) {
    let mut list = RECENT_PAID.lock().unwrap_or_else(|e| e.into_inner());
    if counts_as_paid(status) {
        for (_, e) in list.iter_mut().filter(|(_, e)| e.id == id) {
            e.status = status.into();
        }
    } else {
        list.retain(|(_, e)| e.id != id);
    }
}

pub(super) fn forget_recent(id: &str) {
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, e)| e.id != id);
}

pub(super) fn recent_in_memory() -> Vec<HistoryEntry> {
    let chain = crate::chain::active_chain().chain_id;
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(c, _)| *c == chain)
        .map(|(_, e)| e.clone())
        .collect()
}

/// 최근 `window` 안에 손상된 내역 파일을 `.broken.<초>.json` 으로 치운 이력이 있는지 확인한다.
/// 치운 파일에 최근 결제가 포함됐을 수 있으므로 자율 결제 중복 검사에서 보수적으로 차단한다.
pub(super) fn set_aside_recently(hot: &std::path::Path, now: u64, window: u64) -> bool {
    let (Some(dir), Some(stem)) = (hot.parent(), hot.file_stem().and_then(|s| s.to_str())) else {
        return true;
    };
    let Ok(rd) = fs::read_dir(dir) else {
        return true;
    };
    let prefix = format!("{stem}.broken.");
    rd.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|secs| secs.parse::<u64>().ok())
            .is_some_and(|at| now.saturating_sub(at) <= window)
    })
}

/// 송금이 실행됐거나 실행됐을 가능성이 있는 상태인지 판별한다.
fn counts_as_paid(status: &str) -> bool {
    // settle_failed 는 서버 응답만으로 서명 무효가 확정되지 않으므로 체인 확인 전까지 포함.
    matches!(status, "sent" | "signed" | "settled" | "unknown" | "settle_failed")
}

/// `window` 안에 같은 토큰·받는 주소·금액의 결제가 있었으면 경과 초를 반환한다.
/// 금액은 수치로 비교하며, 기록 금액을 파싱할 수 없으면 보수적으로 동일 결제로 취급한다.
pub(super) fn last_same_payment(
    list: &[HistoryEntry],
    token: &str,
    to: &str,
    amount: &str,
    now: u64,
    window: u64,
    parse: impl Fn(&str) -> Option<alloy::primitives::U256>,
) -> Option<u64> {
    let want = parse(amount)?;
    list.iter()
        .filter(|e| counts_as_paid(&e.status))
        .filter(|e| e.token == token && e.to.trim().eq_ignore_ascii_case(to.trim()))
        .filter(|e| e.ts <= now && now - e.ts <= window)
        .filter(|e| parse(&e.amount).is_none_or(|a| a == want))
        .map(|e| now - e.ts)
        .min()
}

/// 현재 계정 소유 기록 중 `last_same_payment` 결과를 반환한다.
fn same_payment_in(mut list: Vec<HistoryEntry>, token: &str, to: &str, amount: &str) -> Option<u64> {
    let owner = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    list.retain(|e| crate::policy::history_owned_by(e, &owner));
    let dec = crate::chain::active_chain().usdc_decimals;
    last_same_payment(
        &list,
        token,
        to,
        amount,
        now_secs(),
        REPEAT_WINDOW_SECS,
        |a| {
            if token == "ETH" {
                crate::limits::parse_eth_nonneg(a).ok()
            } else {
                crate::limits::parse_usdc_nonneg(a, dec).ok()
            }
        },
    )
}

/// 본 파일과 보관 파일 끝부분에서 최근 동일 결제 경과 시간을 조회한다(승인 창 안내용).
fn recent_same_payment(token: &str, to: &str, amount: &str) -> Option<u64> {
    let hot = history_path().ok()?;
    let mut list = read_history_at(&hot);
    list.extend(archive_tail(&crate::policy::history_archive_path(&hot)));
    same_payment_in(list, token, to, amount)
}

/// 보관 파일 끝부분이 `window` 전체를 덮는지 판별한다.
/// 부분 읽기인 경우 가장 오래된 기록이 `window` 를 엄격히(`>`) 넘어야 잘린 앞부분에 창 내 기록이 없다.
pub(super) fn archive_covers_window(tail: &[HistoryEntry], whole: bool, now: u64, window: u64) -> bool {
    whole
        || tail
            .iter()
            .map(|e| e.ts)
            .min()
            .is_some_and(|oldest| now.saturating_sub(oldest) > window)
}

/// `autopay_needs_human_for_repeat` 의 파일 무결성·창 검사 본체(본 파일은 한 번만 읽는다).
pub(super) fn needs_human_for_repeat_at(
    hot: &std::path::Path,
    now: u64,
    in_memory: Vec<HistoryEntry>,
    has_same: impl FnOnce(Vec<HistoryEntry>) -> bool,
) -> bool {
    let mut list = match read_history_checked(hot) {
        HistoryRead::Loaded(list) => list,
        HistoryRead::Missing => Vec::new(),
        HistoryRead::Unreadable => return true,
    };
    if set_aside_recently(hot, now, REPEAT_WINDOW_SECS) {
        return true;
    }
    let Ok((tail, whole)) = archive_tail_checked(&crate::policy::history_archive_path(hot)) else {
        return true;
    };
    if !archive_covers_window(&tail, whole, now, REPEAT_WINDOW_SECS) {
        return true;
    }
    list.extend(tail);
    list.extend(in_memory);
    has_same(list)
}

/// 자율 결제 중복 검사: 최근 동일 결제가 있거나 내역 무결성·창 전체를 확인할 수 없으면 true(사람 승인).
pub(crate) fn autopay_needs_human_for_repeat(token: &str, to: &str, amount: &str) -> bool {
    let Ok(hot) = history_path() else {
        return true;
    };
    needs_human_for_repeat_at(&hot, now_secs(), recent_in_memory(), |list| {
        same_payment_in(list, token, to, amount).is_some()
    })
}

/// 승인 창 경고 표시용 최근 동일 결제 경과 시간(초) 조회.
#[tauri::command]
pub(crate) fn recent_same_payment_secs(token: String, to: String, amount: String) -> Option<u64> {
    recent_same_payment(&token, &to, &amount)
}
