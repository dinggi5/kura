// 등록 토큰 송금 내역. 한도 예약이 없어 환불 대상이 되지 않고, 유사 주소 검사에는 일반 송금처럼 쓰인다.
use super::{
    finish_at, forget_recent, history_guard, history_path, new_record_id,
    pending_settled_elsewhere, record_at_with, remember_recent, settle_recent, HistoryEntry,
    RecordError, HISTORY_CAP,
};
use crate::store::now_secs;
use crate::tokens::Token;

fn token_entry(
    from: &str,
    token: &Token,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
) -> HistoryEntry {
    HistoryEntry {
        ts: now_secs(),
        token: token.symbol.clone(),
        token_address: token.address.clone(),
        to: to.into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        id: new_record_id(),
        from: from.into(),
        ..Default::default()
    }
}

/// 서명한 거래를 제출 직전에 "unknown" + 해시로 디스크까지 동기화해 선기록한다.
/// `Err(Some(id))` 는 줄은 기록됐으나 디렉터리 동기화만 실패한 상태다.
pub(crate) fn log_token_pending(
    from: &str,
    token: &Token,
    to: &str,
    amount: &str,
    hash: &str,
) -> Result<String, Option<String>> {
    if from.trim().is_empty() {
        return Err(None);
    }
    let entry = token_entry(from, token, to, amount, "unknown", hash);
    let id = entry.id.clone();
    remember_recent(&entry);
    let _g = history_guard();
    let written = history_path()
        .map_err(RecordError::NotWritten)
        .and_then(|path| record_at_with(&path, entry, HISTORY_CAP, true));
    match written {
        Ok(()) => Ok(id),
        Err(RecordError::InPlace(e)) => {
            eprintln!("[history] 기록을 디스크까지 못 내림: {e}");
            Err(Some(id))
        }
        Err(RecordError::NotWritten(e)) => {
            eprintln!("[history] 기록 실패: {e}");
            forget_recent(&id);
            Err(None)
        }
    }
}

/// 선기록한 줄을 최종 상태로 마감한다. 선기록이 없으면(`id` 없음) 시도만 남긴다.
pub(crate) fn finish_token_pending(
    id: Option<&str>,
    token: &Token,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
) {
    let Some(id) = id else {
        return log_token_attempt(token, to, amount, status, detail);
    };
    settle_recent(id, status);
    let guard = history_guard();
    let Ok(path) = history_path() else {
        return;
    };
    match finish_at(&path, id, status, detail) {
        Ok(true) => {}
        Ok(false) => {
            drop(guard);
            if !pending_settled_elsewhere(&path, id) {
                log_token_attempt(token, to, amount, status, detail);
            }
        }
        Err(e) => eprintln!("[history] 결말 기록 실패: {e}"),
    }
}

/// 부가 로그이므로 실패해도 송금 흐름을 막지 않는다.
pub(crate) fn log_token_attempt(token: &Token, to: &str, amount: &str, status: &str, detail: &str) {
    let from = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    let entry = token_entry(&from, token, to, amount, status, detail);
    remember_recent(&entry);
    let _g = history_guard();
    let Ok(path) = history_path() else {
        return;
    };
    if let Err(RecordError::NotWritten(e) | RecordError::InPlace(e)) =
        record_at_with(&path, entry, HISTORY_CAP, false)
    {
        eprintln!("[history] 기록 실패: {e}");
    }
}
