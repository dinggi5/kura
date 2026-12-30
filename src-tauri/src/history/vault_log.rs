// 온체인 금고 작업 내역. 한도 예약이 없고 일반 결제 연타 감지와 섞이지 않도록 분리해 기록한다.
use super::{
    finish_at, history_guard, history_path, new_record_id, pending_settled_elsewhere,
    record_at_with, RecordError, HISTORY_CAP,
};
use crate::policy::HistoryEntry;
use crate::store::now_secs;

#[allow(clippy::too_many_arguments)]
fn vault_entry(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    (status, detail): (&str, &str),
    vault_action: &str,
    vault_address: &str,
) -> HistoryEntry {
    HistoryEntry {
        ts: now_secs(),
        token: token.into(),
        to: to.into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        id: new_record_id(),
        from: from.into(),
        vault_action: vault_action.into(),
        vault_address: vault_address.into(),
        ..Default::default()
    }
}

/// 서명한 금고 tx 를 제출 직전에 "unknown" + 해시로 디스크까지 동기화해 선기록한다.
/// `Err(Some(id))` 는 줄은 기록됐으나 디렉터리 동기화만 실패한 상태로, 호출자가 제출을 중단하고
/// 해당 id 를 "failed" 로 정리해야 한다.
pub(crate) fn log_vault_pending(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    hash: &str,
    vault_action: &str,
    vault_address: &str,
) -> Result<String, Option<String>> {
    if from.trim().is_empty() {
        return Err(None);
    }
    let entry = vault_entry(
        from,
        token,
        to,
        amount,
        ("unknown", hash),
        vault_action,
        vault_address,
    );
    let id = entry.id.clone();
    let _g = history_guard();
    let path = history_path().map_err(|_| None)?;
    match record_at_with(&path, entry, HISTORY_CAP, true) {
        Ok(()) => Ok(id),
        Err(RecordError::InPlace(e)) => {
            eprintln!("[history] 기록을 디스크까지 못 내림: {e}");
            Err(Some(id))
        }
        Err(RecordError::NotWritten(e)) => {
            eprintln!("[history] 기록 실패: {e}");
            Err(None)
        }
    }
}

/// 선기록한 금고 항목을 최종 상태로 마감한다. 폴백 시에도 `vault_action`·`vault_address`를 보존하고
/// 일반 결제 메모리 캐시(`RECENT_PAID`)를 건드리지 않는다.
#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_vault_pending(
    id: &str,
    token: &str,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
    vault_action: &str,
    vault_address: &str,
) {
    let _g = history_guard();
    let Ok(path) = history_path() else {
        return;
    };
    match finish_at(&path, id, status, detail) {
        Ok(true) => {}
        Ok(false) => {
            drop(_g);
            if !pending_settled_elsewhere(&path, id) {
                log_vault_attempt(token, to, amount, status, detail, vault_action, vault_address);
            }
        }
        Err(e) => eprintln!("[history] 금고 결말 기록 실패: {e}"),
    }
}

/// 제출 전에 끝난 금고 작업 시도를 기록한다(부가 로그이므로 실패해도 흐름을 막지 않는다).
pub(crate) fn log_vault_attempt(
    token: &str,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
    vault_action: &str,
    vault_address: &str,
) {
    let from = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    let entry = vault_entry(
        &from,
        token,
        to,
        amount,
        (status, detail),
        vault_action,
        vault_address,
    );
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
