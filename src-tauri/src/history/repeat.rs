// 단시간 중복 결제 감지 — 메모리 캐시·보관 파일 창 검사·승인 창 조회 커맨드.

use super::corpus::{window, GuardScope};
use super::guard::{in_window, units};
use super::HistoryEntry;
use crate::policy::{is_active_payment_status as counts_as_paid, REPEAT_WINDOW_SECS};
use crate::store::now_secs;
use std::fs;

#[cfg(test)]
struct RecentItem {
    test_dir: Option<std::path::PathBuf>,
    chain: u64,
    entry: HistoryEntry,
}

#[cfg(not(test))]
struct RecentItem {
    chain: u64,
    entry: HistoryEntry,
}

/// 최근 결제 시도 메모리 캐시 `(chain_id, entry)` (10분 창).
/// 디스크 기록이 실패해도 같은 프로세스의 자율 결제 중복 검사가 방금 나간 결제를 감지하게 한다.
static RECENT_PAID: std::sync::Mutex<Vec<RecentItem>> = std::sync::Mutex::new(Vec::new());

pub(super) fn remember_recent(entry: &HistoryEntry) {
    if !counts_as_paid(&entry.status) {
        return;
    }
    let chain = crate::chain::active_chain().chain_id;
    let mut list = RECENT_PAID.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_secs();
    list.retain(|item| now.saturating_sub(item.entry.ts) <= REPEAT_WINDOW_SECS);
    list.push(RecentItem {
        #[cfg(test)]
        test_dir: crate::store::test_dir::get(),
        chain,
        entry: entry.clone(),
    });
}

/// 선기록한 "unknown" 항목의 메모리 사본을 최종 상태로 갱신한다(미전송이면 제거).
pub(super) fn settle_recent(id: &str, status: &str) {
    let mut list = RECENT_PAID.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(test)]
    let scope = crate::store::test_dir::get();
    let matches_scope = |item: &RecentItem| -> bool {
        #[cfg(test)]
        {
            item.test_dir == scope
        }
        #[cfg(not(test))]
        {
            let _ = item;
            true
        }
    };
    if counts_as_paid(status) {
        for item in list
            .iter_mut()
            .filter(|item| matches_scope(item) && item.entry.id == id)
        {
            item.entry.status = status.into();
        }
    } else {
        list.retain(|item| !(matches_scope(item) && item.entry.id == id));
    }
}

pub(super) fn forget_recent(id: &str) {
    #[cfg(test)]
    let scope = crate::store::test_dir::get();
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|item| {
            #[cfg(test)]
            if item.test_dir != scope {
                return true;
            }
            item.entry.id != id
        });
}

#[cfg(test)]
pub(crate) fn clear_recent_test_dir(dir: &std::path::Path) {
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|item| item.test_dir.as_deref() != Some(dir));
}

#[cfg(test)]
pub(super) fn recent_in_memory() -> Vec<HistoryEntry> {
    recent_for_chain(crate::chain::active_chain().chain_id)
}

pub(super) fn recent_for_chain(chain: u64) -> Vec<HistoryEntry> {
    #[cfg(test)]
    let scope = crate::store::test_dir::get();
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|item| {
            #[cfg(test)]
            if item.test_dir != scope {
                return false;
            }
            item.chain == chain
        })
        .map(|item| item.entry.clone())
        .collect()
}

/// 최근 `window` 안에 손상된 내역 파일을 `.broken.<초>.json` 으로 치운 이력이 있는지 확인한다.
/// 치운 파일에 최근 결제가 포함됐을 수 있으므로 자율 결제 중복 검사에서 보수적으로 차단한다.
pub(super) fn set_aside_recently(hot: &std::path::Path, now: u64, window: u64) -> bool {
    let (Some(dir), Some(stem)) = (hot.parent(), hot.file_stem().and_then(|s| s.to_str())) else {
        return true;
    };
    let Ok(mut rd) = fs::read_dir(dir) else {
        return true;
    };
    let prefix = format!("{stem}.broken.");
    rd.any(|e| {
        let Ok(e) = e else { return true };
        let name = e.file_name().to_string_lossy().into_owned();
        name.strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|secs| secs.parse::<u64>().ok())
            .is_some_and(|at| now.saturating_sub(at) <= window)
    })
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
        .filter(|e| e.vault_action.is_empty())
        .filter(|e| e.token == token && e.to.trim().eq_ignore_ascii_case(to.trim()))
        .filter(|e| in_window(e.ts, now, window))
        .filter(|e| parse(&e.amount).is_none_or(|a| a == want))
        .map(|e| now - e.ts)
        .min()
}

fn recent_same_payment(token: &str, to: &str, amount: &str) -> Result<Option<u64>, ()> {
    let scope = GuardScope::active().map_err(|_| ())?;
    let now = now_secs();
    let rows = window(&scope, now)?;
    units(token, amount).ok_or(())?;
    Ok(last_same_payment(
        &rows,
        token,
        to,
        amount,
        now,
        REPEAT_WINDOW_SECS,
        |s| units(token, s),
    ))
}

/// 보관 파일 끝부분이 `window` 전체를 덮는지 판별한다.
/// 부분 읽기인 경우 가장 오래된 기록이 `window` 를 엄격히(`>`) 넘어야 잘린 앞부분에 창 내 기록이 없다.
pub(super) fn archive_covers_window(
    tail: &[HistoryEntry],
    whole: bool,
    now: u64,
    window: u64,
) -> bool {
    whole
        || tail
            .iter()
            .map(|e| e.ts)
            .min()
            .is_some_and(|oldest| now.saturating_sub(oldest) > window)
}

/// 자율 결제 중복 검사: 최근 동일 결제가 있거나 내역 무결성·창 전체를 확인할 수 없으면 true(사람 승인).
#[cfg(test)]
pub(crate) fn autopay_needs_human_for_repeat(token: &str, to: &str, amount: &str) -> bool {
    !matches!(recent_same_payment(token, to, amount), Ok(None))
}

/// 승인 창 경고 표시용 최근 동일 결제 경과 시간(초) 조회.
#[tauri::command]
pub(crate) fn recent_same_payment_secs(token: String, to: String, amount: String) -> Option<u64> {
    recent_same_payment(&token, &to, &amount).ok().flatten()
}
