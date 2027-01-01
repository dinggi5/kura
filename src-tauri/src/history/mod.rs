// 거래 내역 기록·선기록 마감 및 조회 커맨드.
//
// 모든 송금·서명 시도(성공·차단·실패)를 체인·계정별 history 파일에 기록한다.
// 보관 파일 입출력(`archive`), 단시간 중복 감지(`repeat`), 체인 확인·x402 정산(`settle`)은 하위 모듈에 둔다.

mod archive;
pub(crate) mod corpus;
pub(crate) mod export;
pub(crate) mod guard;
mod pending;
mod receipt;
mod repeat;
pub(crate) mod pins;
pub(crate) mod reserved;
pub(crate) mod savings;
mod settle;
mod signed;
pub(crate) mod verify;
mod token_log;
mod vault_log;
#[cfg(test)]
mod tests;

pub(crate) use crate::policy::HistoryEntry;
pub(crate) use repeat::*;
pub(crate) use settle::*;
pub(crate) use signed::*;
pub(crate) use token_log::{finish_token_pending, log_token_attempt, log_token_pending};
pub(crate) use vault_log::{finish_vault_pending, log_vault_attempt, log_vault_pending};

use archive::{
    append_archive, read_archive_rows, read_history_at, read_history_checked, with_entry,
    HistoryRead,
};
use repeat::{forget_recent, remember_recent, settle_recent};

use crate::chain::chain_file;
use crate::i18n::ts;
use crate::limits::ledger::Reservation;
use crate::settings::redact_urls;
use crate::store::{data_dir, now_secs, write_json};
use crate::wallet::{account_file, account_file_name};
use std::fs;
use std::path::{Path, PathBuf};

/// 내역 파일의 읽기-수정-쓰기를 직렬화하는 프로세스 내 잠금(기록은 GUI 프로세스만 수행).
/// 동시 송금 완료와 x402 정산 반영이 서로의 갱신을 덮어쓰는 것을 막는다.
static HISTORY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn history_guard() -> std::sync::MutexGuard<'static, ()> {
    HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 본 파일이 유지하는 최신 기록 상한(초과분은 보관 파일로 이동).
const HISTORY_CAP: usize = crate::policy::HISTORY_HOT_CAP;

/// 활성 계정(고정값 우선)의 체인·계정별 내역 파일 경로.
fn history_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join(account_file("history")))
}

/// 지정 계정의 체인별 내역 파일 경로(x402 정산 교차 반영 및 체인 확인용).
fn history_path_for(index: u32) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(account_file_name(&chain_file("history"), index)))
}

/// 송금·서명 시도 1건을 내역에 추가한다(부가 로그이므로 실패해도 송금 흐름을 막지 않는다).
/// 상한 초과분은 보관 파일로 이동하며, 이동 실패 시 자르지 않고 본 파일에 유지한다.
/// 본 파일이 손상됐으면 덮어쓰지 않고 `.broken.<초>.json` 으로 옮긴 뒤 새 파일을 시작한다.
pub(crate) fn log_attempt(token: &str, to: &str, amount: &str, status: &str, detail: &str) {
    log_entry(token, to, amount, status, detail);
}

/// 서명한 tx 를 제출 직전에 "unknown" + 해시로 디스크까지 동기화해 선기록한다.
/// 제출 중 앱이 종료돼도 체인 확인(`confirm`)이 해시로 결말을 추적할 수 있게 한다.
/// `Err(Some(id))` 는 파일에 줄이 기록됐으나 디렉터리 동기화만 실패한 상태로, 호출자가
/// 제출을 중단하고 해당 id 를 "failed" 로 정리해야 한다.
#[cfg(test)]
pub(crate) fn log_pending(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    hash: &str,
    reservation: &Reservation,
) -> Result<String, Option<String>> {
    log_pending_tagged(from, token, to, amount, hash, reservation, None)
}

pub(crate) fn log_pending_tagged(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    hash: &str,
    reservation: &Reservation,
    tag: Option<&AgentTag>,
) -> Result<String, Option<String>> {
    let tag = tag.filter(|t| !t.agent.is_empty());
    log_entry_with(
        from,
        token,
        to,
        amount,
        ("unknown", hash),
        Some(reservation),
        None,
        tag,
    )
}

/// 미전송 확정 뒤 즉시 한도 환불 저장에 실패한 시도를 예약 ID와 함께 기록한다.
#[cfg(test)]
pub(crate) fn log_refund_pending(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    detail: &str,
    reservation: &Reservation,
) {
    log_refund_pending_tagged(from, token, to, amount, detail, reservation, None);
}

pub(crate) fn log_refund_pending_tagged(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    detail: &str,
    reservation: &Reservation,
    tag: Option<&AgentTag>,
) {
    let tag = tag.filter(|t| !t.agent.is_empty());
    let _ = log_entry_with(
        from,
        token,
        to,
        amount,
        ("refund_pending", detail),
        Some(reservation),
        None,
        tag,
    );
}

/// `log_pending` 으로 선기록한 줄을 최종 상태로 갱신한다(아직 "unknown" 인 경우에만).
/// 그사이 체인 확인이 먼저 결말을 적었으면 덮어쓰지 않는다.
pub(crate) fn finish_pending(
    id: &str,
    token: &str,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
) {
    // 확실한 실패가 메모리 중복 검사 창에 "unknown" 으로 남지 않도록 메모리 사본도 동기화한다.
    settle_recent(id, status);
    let _g = history_guard();
    let Ok(path) = history_path() else {
        return;
    };
    match finish_at(&path, id, status, detail) {
        Ok(true) => {}
        Ok(false) => {
            drop(_g);
            if !pending_settled_elsewhere(&path, id) {
                log_attempt(token, to, amount, status, detail);
            }
        }
        Err(e) => eprintln!("[history] 결말 기록 실패: {e}"),
    }
}

/// `finish_pending` 의 본체(본 파일과 보관 파일 모두 갱신해 넘침·크래시 사본에도 결말을 반영).
fn finish_at(path: &Path, id: &str, status: &str, detail: &str) -> Result<bool, String> {
    let pending = |e: &HistoryEntry| e.id == id && e.status == "unknown";
    let finish = |e: &mut HistoryEntry| {
        e.status = status.into();
        e.detail = detail.into();
    };
    let mut list = read_history_at(path);
    let mut done = false;
    if let Some(e) = list.iter_mut().find(|e| pending(e)) {
        finish(e);
        write_json(path.to_path_buf(), &list)?;
        done = true;
    }
    let archive = crate::policy::history_archive_path(path);
    let Ok(mut rows) = read_archive_rows(&archive) else {
        return Ok(done);
    };
    let Some(row) = rows
        .iter_mut()
        .find(|(_, e)| e.as_ref().is_some_and(pending))
    else {
        return Ok(done);
    };
    if let Some(e) = row.1.as_mut() {
        finish(e);
        row.0 = serde_json::to_vec(e).map_err(|e| e.to_string())?;
    }
    let mut body = Vec::new();
    for (raw, _) in &rows {
        body.extend_from_slice(raw);
        body.push(b'\n');
    }
    crate::store::write_atomic(&archive, &body)?;
    Ok(true)
}

/// 해당 id 가 본 파일(이미 다른 상태)이나 보관 파일에 존재하는지 확인한다.
/// 중복 줄 추가로 인한 이중 환불을 막기 위해 보관 파일 읽기 실패 시에도 보수적으로 true 를 반환한다.
fn pending_settled_elsewhere(path: &Path, id: &str) -> bool {
    let _g = history_guard();
    if read_history_at(path).iter().any(|e| e.id == id) {
        return true;
    }
    match read_archive_rows(&crate::policy::history_archive_path(path)) {
        Ok(rows) => rows
            .iter()
            .any(|(_, e)| e.as_ref().is_some_and(|e| e.id == id)),
        Err(_) => true,
    }
}

/// 내역 1건을 기록하고 생성된 id 를 반환한다(실패 시 None).
fn log_entry(token: &str, to: &str, amount: &str, status: &str, detail: &str) -> Option<String> {
    let from = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    log_entry_with(&from, token, to, amount, (status, detail), None, None, None).ok()
}

/// 예약한 거래는 제출 전에 내역과 중복 검사 기록을 디스크에 동기화한다.
#[allow(clippy::too_many_arguments)]
fn log_entry_with(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    (status, detail): (&str, &str),
    reservation: Option<&Reservation>,
    target: Option<(&str, &str)>,
    tag: Option<&AgentTag>,
) -> Result<String, Option<String>> {
    // 보낸 계정이 없으면 미지출을 확인해도 예약액을 환급할 수 없다.
    if reservation.is_some() && from.trim().is_empty() {
        return Err(None);
    }
    let (origin, target_hash) = target.unwrap_or_default();
    let entry = HistoryEntry {
        origin: origin.into(),
        target_hash: target_hash.into(),
        ts: now_secs(),
        token: token.into(),
        to: to.into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        id: reservation.map_or_else(new_record_id, |r| r.id.clone()),
        from: from.into(),
        reserved_day: reservation.map_or(0, |r| r.day),
        spend_owner: reservation.map(|r| r.owner.to_string()),
        agent: tag.map(|t| t.agent.clone()).unwrap_or_default(),
        project: tag.map(|t| t.project.clone()).unwrap_or_default(),
        mandate: tag.map(|t| t.mandate.clone()).unwrap_or_default(),
        auto: reservation.is_some_and(|r| r.auto),
        ..Default::default()
    };
    // 디스크 저장 실패 시에도 10분 중복 검사가 동작하도록 메모리에 기록한다.
    remember_recent(&entry);
    let id = entry.id.clone();
    let _g = history_guard();
    let path = history_path().map_err(|_| None)?;
    let durable = reservation.is_some();
    match record_at_with(&path, entry, HISTORY_CAP, durable) {
        Ok(()) => Ok(id),
        Err(RecordError::InPlace(e)) => {
            eprintln!("[history] 기록을 디스크까지 못 내림: {e}");
            Err(Some(id))
        }
        Err(RecordError::NotWritten(e)) => {
            eprintln!("[history] 기록 실패: {e}");
            // 선기록(durable) 실패 시 호출자가 제출하지 않으므로 메모리 표식도 제거한다.
            if durable {
                forget_recent(&id);
            }
            Err(None)
        }
    }
}

/// 내역 기록 오류(줄이 파일에 기록됐는지 여부를 구분).
enum RecordError {
    NotWritten(String),
    /// 파일 교체는 완료됐으나 디렉터리 동기화에 실패(durable 쓰기 전용).
    InPlace(String),
}

impl From<String> for RecordError {
    fn from(e: String) -> Self {
        RecordError::NotWritten(e)
    }
}

/// 기록 고유 번호(나노초 시각 + PID + 프로세스 내 순번).
pub(crate) fn new_record_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}-{:x}-{n:x}", std::process::id())
}

/// 테스트용 내역 기록 진입점(경로 주입).
#[cfg(test)]
fn record_at(path: &PathBuf, entry: HistoryEntry, cap: usize) -> Result<(), String> {
    record_at_with(path, entry, cap, false).map_err(|e| match e {
        RecordError::NotWritten(m) | RecordError::InPlace(m) => m,
    })
}

fn record_at_with(
    path: &PathBuf,
    entry: HistoryEntry,
    cap: usize,
    durable: bool,
) -> Result<(), RecordError> {
    let existing = match read_history_checked(path) {
        HistoryRead::Loaded(list) => list,
        HistoryRead::Missing => Vec::new(),
        HistoryRead::Unreadable => {
            let aside = path.with_extension(format!("broken.{}.json", now_secs()));
            fs::rename(path, &aside).map_err(|e| e.to_string())?;
            Vec::new()
        }
    };
    let (mut list, evicted) = with_entry(existing, entry, cap);
    if !evicted.is_empty()
        && append_archive(&crate::policy::history_archive_path(path), &evicted).is_err()
    {
        list.extend(evicted); // 보관 이동 실패 시 본 파일에서 자르지 않음
    }
    if !durable {
        return Ok(write_json(path.clone(), &list)?);
    }
    let json = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    crate::store::write_atomic_durable(path, json.as_bytes()).map_err(|e| match e {
        crate::store::DurableError::NotWritten(m) => RecordError::NotWritten(m),
        crate::store::DurableError::NotDurable(m) => RecordError::InPlace(m),
    })
}

/// 출력 전 detail 에 포함된 URL 을 `[RPC]` 로 마스킹한다.
fn redact_details(mut list: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
    for e in &mut list {
        e.detail = redact_urls(&e.detail);
    }
    list
}

/// 활성 계정 조회·경로 계산·입금 읽기를 주입받아 최신 `limit` 건의 통합 내역을 반환한다.
/// 활성 계정을 확정하지 못하면 빈 소유자 폴백 없이 오류를 반환해 다른 계정·이전 지갑 기록 노출을 막는다.
fn get_history_for(
    limit: usize,
    account: Result<crate::wallet::Account, String>,
    path_for: impl FnOnce(u32) -> Result<PathBuf, String>,
    deposits: impl FnOnce() -> Vec<crate::policy::Deposit>,
) -> Result<Vec<HistoryEntry>, String> {
    let acc = account?;
    let owner = acc.address.trim();
    if owner.is_empty() {
        return Err(ts!(
            "현재 계정 주소를 확인하지 못했습니다",
            "Couldn't determine the active account address"
        )
        .into());
    }
    let path = path_for(acc.index)?;
    let sent = crate::policy::read_sent_history(&path, limit, owner);
    let mut list = crate::policy::merge_received(redact_details(sent), &deposits());
    list.truncate(limit);
    Ok(list)
}

/// 보낸 내역(본 파일 + 보관 파일)과 입금 내역을 시각순으로 병합해 최신 `limit` 건을 반환한다.
#[tauri::command]
pub(crate) fn get_history(limit: Option<usize>) -> Result<Vec<HistoryEntry>, String> {
    get_history_for(
        limit.unwrap_or(HISTORY_CAP),
        crate::wallet::active_account(),
        history_path_for,
        crate::deposits::read_deposits,
    )
}
