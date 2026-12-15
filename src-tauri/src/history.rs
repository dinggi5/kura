// 거래 내역 + x402 정산 추적.
//
// 모든 송금·서명 시도(성공·차단·실패)를 체인·계정별 history 파일에 기록한다.
// MCP 가 x402 정산 결과를 ~/.jigap/x402_settlements.json 에 기록하면, GUI 폴링이 읽어
// 매칭되는 "signed" 항목(detail=nonce)을 "settled" 또는 "settle_failed" 로 갱신한다.

use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

use crate::chain::chain_file;
use crate::settings::redact_urls;
use crate::store::{jigap_dir, now_secs, write_json};
use crate::wallet::{account_file, account_file_name};

/// 내역 파일의 읽기-수정-쓰기를 직렬화하는 프로세스 내 잠금(기록은 GUI 프로세스만 수행).
/// 동시 송금 완료와 x402 정산 반영이 서로의 갱신을 덮어쓰는 것을 막는다.
static HISTORY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn history_guard() -> std::sync::MutexGuard<'static, ()> {
    HISTORY_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 거래 내역 1건의 형식(MCP·CLI 공용 정본 `policy::HistoryEntry`).
pub(crate) use crate::policy::HistoryEntry;

/// 본 파일이 유지하는 최신 기록 상한(초과분은 보관 파일로 이동).
const HISTORY_CAP: usize = crate::policy::HISTORY_HOT_CAP;

/// 활성 계정(고정값 우선)의 체인·계정별 내역 파일 경로.
fn history_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(account_file("history")))
}

/// 지정 계정의 체인별 내역 파일 경로(x402 정산 교차 반영 및 체인 확인용).
fn history_path_for(index: u32) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(account_file_name(&chain_file("history"), index)))
}

fn read_history_at(path: &PathBuf) -> Vec<HistoryEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 내역 파일이 존재하지만 읽거나 파싱할 수 없는 상태인지 판별한다(파일 없음과 구분).
fn history_unreadable(path: &PathBuf) -> bool {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str::<Vec<HistoryEntry>>(&s).is_err(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// 새 항목을 맨 앞에 추가하고 상한(`cap`)을 넘긴 오래된 항목을 분리한다.
fn with_entry(
    mut list: Vec<HistoryEntry>,
    entry: HistoryEntry,
    cap: usize,
) -> (Vec<HistoryEntry>, Vec<HistoryEntry>) {
    list.insert(0, entry);
    let evicted = if list.len() > cap {
        list.split_off(cap)
    } else {
        Vec::new()
    };
    (list, evicted)
}

/// 밀려난 항목을 오래된 순 JSONL 로 직렬화한다.
/// 보관 파일 끝부분(`tail`)과 겹치는 접두 구간은 제외해, 보관 덧붙이기 후 본 파일 저장 전
/// 크래시가 발생해도 중복 기록되지 않게 한다(고유 `id` 로 실제 동일 금액 연속 결제를 구분).
fn archive_lines(evicted: &[HistoryEntry], tail: &[HistoryEntry]) -> String {
    let oldest_first: Vec<&HistoryEntry> = evicted.iter().rev().collect();
    let overlap = (1..=oldest_first.len().min(tail.len()))
        .rev()
        .find(|&m| {
            tail[tail.len() - m..]
                .iter()
                .zip(&oldest_first[..m])
                .all(|(a, b)| a == *b)
        })
        .unwrap_or(0);
    let mut out = String::new();
    for e in &oldest_first[overlap..] {
        if let Ok(line) = serde_json::to_string(e) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// 보관 파일 끝부분(최대 256KB)의 기록을 오래된 순으로 읽는다.
/// UTF-8 멀티바이트 경계에서 잘릴 수 있어 손실 허용 변환을 쓰고, 잘린 첫 줄은 건너뛴다.
fn archive_tail(path: &std::path::Path) -> Vec<HistoryEntry> {
    read_archive_tail(path, false)
        .map(|(v, _)| v)
        .unwrap_or_default()
}

/// `archive_tail` 의 엄격 버전. 반환은 `(목록, 파일 전체 읽기 여부)` 다.
/// 자율 결제 중복 검사는 읽기 실패나 깨진 줄(256KB 경계로 잘린 첫 줄 제외)을 오류로 반환해
/// 확인 불가 상태를 "중복 없음"으로 오판하지 않게 한다.
fn archive_tail_checked(path: &std::path::Path) -> Result<(Vec<HistoryEntry>, bool), ()> {
    read_archive_tail(path, true)
}

fn read_archive_tail(path: &std::path::Path, strict: bool) -> Result<(Vec<HistoryEntry>, bool), ()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(_) => return Err(()),
    };
    let len = f.metadata().map_err(|_| ())?.len();
    let start = len.saturating_sub(256 * 1024);
    f.seek(SeekFrom::Start(start)).map_err(|_| ())?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(|_| ())?;
    let text = String::from_utf8_lossy(&bytes);
    let mut list = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(e) => list.push(e),
            Err(_) if !strict || (i == 0 && start > 0) => {}
            Err(_) => return Err(()),
        }
    }
    Ok((list, start == 0))
}

/// 밀려난 기록을 보관 파일 끝에 한 번의 쓰기와 fsync 로 덧붙인다.
/// 직전 쓰기가 개행 없이 중단됐으면 개행을 먼저 넣어 새 줄이 반쪽 줄에 붙지 않게 한다.
fn append_archive(path: &std::path::Path, evicted: &[HistoryEntry]) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut body = archive_lines(evicted, &archive_tail(path));
    if body.is_empty() {
        return Ok(());
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len > 0 {
        let mut last = [0u8; 1];
        f.seek(SeekFrom::Start(len - 1))
            .map_err(|e| e.to_string())?;
        f.read_exact(&mut last).map_err(|e| e.to_string())?;
        if last[0] != b'\n' {
            body.insert(0, '\n');
        }
    }
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())
}

/// 송금·서명 시도 1건을 내역에 추가한다(부가 로그이므로 실패해도 송금 흐름을 막지 않는다).
/// 상한 초과분은 보관 파일로 이동하며, 이동 실패 시 자르지 않고 본 파일에 유지한다.
/// 본 파일이 손상됐으면 덮어쓰지 않고 `.broken.<초>.json` 으로 옮긴 뒤 새 파일을 시작한다.
pub(crate) fn log_attempt(token: &str, to: &str, amount: &str, status: &str, detail: &str) {
    log_entry(token, to, amount, status, detail);
}

/// 서명한 tx 를 제출 직전에 "unknown" + 해시로 디스크까지 동기화해 선기록한다.
/// 제출 중 앱이 종료돼도 체인 확인(`confirm.rs`)이 해시로 결말을 추적할 수 있게 한다.
/// `Err(Some(id))` 는 파일에 줄이 기록됐으나 디렉터리 동기화만 실패한 상태로, 호출자가
/// 제출을 중단하고 해당 id 를 "failed" 로 정리해야 한다.
pub(crate) fn log_pending(
    token: &str,
    to: &str,
    amount: &str,
    hash: &str,
    reserved_day: u64,
) -> Result<String, Option<String>> {
    log_entry_with(token, to, amount, "unknown", hash, true, reserved_day)
}

/// x402 서명("signed")을 예약 일자와 함께 디스크까지 동기화해 기록한다.
/// 기록에 실패(`Err`)하면 호출자는 서명을 외부로 내보내지 않는다.
pub(crate) fn log_signed(
    token: &str,
    to: &str,
    amount: &str,
    nonce: &str,
    reserved_day: u64,
) -> Result<String, Option<String>> {
    log_entry_with(token, to, amount, "signed", nonce, true, reserved_day)
}

/// `log_pending` 으로 선기록한 줄을 최종 상태로 갱신한다(아직 "unknown" 인 경우에만).
/// 그사이 체인 확인이 먼저 결말을 적었으면 덮어쓰지 않는다.
pub(crate) fn finish_pending(id: &str, token: &str, to: &str, amount: &str, status: &str, detail: &str) {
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
fn finish_at(path: &PathBuf, id: &str, status: &str, detail: &str) -> Result<bool, String> {
    let pending = |e: &HistoryEntry| e.id == id && e.status == "unknown";
    let finish = |e: &mut HistoryEntry| {
        e.status = status.into();
        e.detail = detail.into();
    };
    let mut list = read_history_at(path);
    let mut done = false;
    if let Some(e) = list.iter_mut().find(|e| pending(e)) {
        finish(e);
        write_json(path.clone(), &list)?;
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
fn pending_settled_elsewhere(path: &PathBuf, id: &str) -> bool {
    let _g = history_guard();
    if read_history_at(path).iter().any(|e| e.id == id) {
        return true;
    }
    match read_archive_rows(&crate::policy::history_archive_path(path)) {
        Ok(rows) => rows.iter().any(|(_, e)| e.as_ref().is_some_and(|e| e.id == id)),
        Err(_) => true,
    }
}

/// 내역 1건을 기록하고 생성된 id 를 반환한다(실패 시 None).
fn log_entry(token: &str, to: &str, amount: &str, status: &str, detail: &str) -> Option<String> {
    log_entry_with(token, to, amount, status, detail, false, 0).ok()
}

/// `durable = true` 이면 디스크 동기화까지 보장한다(제출 직전 선기록 전용).
/// 전원 차단 시 내역과 중복 검사 기록이 유실되는 것을 막으며, 실패 시 호출자는 제출을 중단한다.
fn log_entry_with(
    token: &str,
    to: &str,
    amount: &str,
    status: &str,
    detail: &str,
    durable: bool,
    reserved_day: u64,
) -> Result<String, Option<String>> {
    let entry = HistoryEntry {
        ts: now_secs(),
        token: token.into(),
        to: to.into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        id: new_record_id(),
        from: crate::wallet::active_account()
            .map(|a| a.address)
            .unwrap_or_default(),
        reserved_day,
        ..Default::default()
    };
    // 디스크 저장 실패 시에도 10분 중복 검사가 동작하도록 메모리에 기록한다.
    remember_recent(&entry);
    let id = entry.id.clone();
    let _g = history_guard();
    let path = history_path().map_err(|_| None)?;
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

/// 최근 결제 시도 메모리 캐시 `(chain_id, entry)` (10분 창).
/// 디스크 기록이 실패해도 같은 프로세스의 자율 결제 중복 검사가 방금 나간 결제를 감지하게 한다.
static RECENT_PAID: std::sync::Mutex<Vec<(u64, HistoryEntry)>> = std::sync::Mutex::new(Vec::new());

fn remember_recent(entry: &HistoryEntry) {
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
fn settle_recent(id: &str, status: &str) {
    let mut list = RECENT_PAID.lock().unwrap_or_else(|e| e.into_inner());
    if counts_as_paid(status) {
        for (_, e) in list.iter_mut().filter(|(_, e)| e.id == id) {
            e.status = status.into();
        }
    } else {
        list.retain(|(_, e)| e.id != id);
    }
}

fn forget_recent(id: &str) {
    RECENT_PAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, e)| e.id != id);
}

fn recent_in_memory() -> Vec<HistoryEntry> {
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
fn set_aside_recently(hot: &std::path::Path, now: u64, window: u64) -> bool {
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

/// 기록 고유 번호(나노초 시각 + PID + 프로세스 내 순번).
fn new_record_id() -> String {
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
    if history_unreadable(path) {
        let aside = path.with_extension(format!("broken.{}.json", now_secs()));
        fs::rename(path, &aside).map_err(|e| e.to_string())?;
    }
    let (mut list, evicted) = with_entry(read_history_at(path), entry, cap);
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

/// 보낸 내역(본 파일 + 보관 파일)과 입금 내역을 시각순으로 병합해 최신 `limit` 건을 반환한다.
#[tauri::command]
pub(crate) fn get_history(limit: Option<usize>) -> Vec<HistoryEntry> {
    let limit = limit.unwrap_or(HISTORY_CAP);
    // 다른 시드 지갑이 남긴 기록이 섞이지 않도록 현재 활성 주소 소유 기록만 필터링한다.
    let owner = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    let sent = history_path()
        .map(|p| crate::policy::read_sent_history(&p, limit, &owner))
        .unwrap_or_default();
    let mut list =
        crate::policy::merge_received(redact_details(sent), &crate::deposits::read_deposits());
    list.truncate(limit);
    list
}

// --- 단시간 중복 결제 감지 ---

/// 자율 결제를 사람 승인으로 전환하는 중복 감지 시간 창(초).
pub(crate) const REPEAT_WINDOW_SECS: u64 = 600;

/// 송금이 실행됐거나 실행됐을 가능성이 있는 상태인지 판별한다.
fn counts_as_paid(status: &str) -> bool {
    // settle_failed 는 서버 응답만으로 서명 무효가 확정되지 않으므로 체인 확인 전까지 포함.
    matches!(status, "sent" | "signed" | "settled" | "unknown" | "settle_failed")
}

/// `window` 안에 같은 토큰·받는 주소·금액의 결제가 있었으면 경과 초를 반환한다.
/// 금액은 수치로 비교하며, 기록 금액을 파싱할 수 없으면 보수적으로 동일 결제로 취급한다.
fn last_same_payment(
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
pub(crate) fn recent_same_payment(token: &str, to: &str, amount: &str) -> Option<u64> {
    let hot = history_path().ok()?;
    let mut list = read_history_at(&hot);
    list.extend(archive_tail(&crate::policy::history_archive_path(&hot)));
    same_payment_in(list, token, to, amount)
}

/// 보관 파일 끝부분이 `window` 전체를 덮는지 판별한다.
/// 부분 읽기인 경우 가장 오래된 기록이 `window` 를 엄격히(`>`) 넘어야 잘린 앞부분에 창 내 기록이 없다.
fn archive_covers_window(tail: &[HistoryEntry], whole: bool, now: u64, window: u64) -> bool {
    whole
        || tail
            .iter()
            .map(|e| e.ts)
            .min()
            .is_some_and(|oldest| now.saturating_sub(oldest) > window)
}

/// 자율 결제 중복 검사: 최근 동일 결제가 있거나 내역 무결성·창 전체를 확인할 수 없으면 true(사람 승인).
pub(crate) fn autopay_needs_human_for_repeat(token: &str, to: &str, amount: &str) -> bool {
    let Ok(hot) = history_path() else {
        return true;
    };
    if history_unreadable(&hot) || set_aside_recently(&hot, now_secs(), REPEAT_WINDOW_SECS) {
        return true;
    }
    let Ok((tail, whole)) = archive_tail_checked(&crate::policy::history_archive_path(&hot)) else {
        return true;
    };
    if !archive_covers_window(&tail, whole, now_secs(), REPEAT_WINDOW_SECS) {
        return true;
    }
    let mut list = read_history_at(&hot);
    list.extend(tail);
    list.extend(recent_in_memory());
    same_payment_in(list, token, to, amount).is_some()
}

/// 승인 창 경고 표시용 최근 동일 결제 경과 시간(초) 조회.
#[tauri::command]
pub(crate) fn recent_same_payment_secs(token: String, to: String, amount: String) -> Option<u64> {
    recent_same_payment(&token, &to, &amount)
}

// --- 체인 확인 결과 반영 (confirm.rs) ---

/// 지정 계정의 체인 확인 후보 목록(본 파일 + 보관 파일 끝 256KB)을 반환한다.
pub(crate) fn read_account_history(index: u32) -> Vec<HistoryEntry> {
    let Ok(hot) = history_path_for(index) else {
        return Vec::new();
    };
    let mut list = read_history_at(&hot);
    list.extend(archive_tail(&crate::policy::history_archive_path(&hot)));
    list
}

/// 잠금 안에서 내역 파일을 다시 읽어 일치 항목(id 우선, 구기록은 전체 필드)에 체인 확인 결과를 반영한다.
/// 저장 실패 시 Err 를 반환해 호출자가 한도를 환불하지 않게 한다.
pub(crate) fn apply_confirmation(
    index: u32,
    original: &HistoryEntry,
    verdict: crate::confirm::Verdict,
) -> Result<bool, String> {
    let _g = history_guard();
    confirm_at(&history_path_for(index)?, original, verdict)
}

/// `apply_confirmation` 내부 구현(호출자가 잠금 보유).
fn confirm_at(
    path: &PathBuf,
    original: &HistoryEntry,
    verdict: crate::confirm::Verdict,
) -> Result<bool, String> {
    let same = |e: &HistoryEntry| {
        if original.id.is_empty() {
            e == original
        } else {
            e.id == original.id
        }
    };
    let mut list = read_history_at(path);
    let archive = crate::policy::history_archive_path(path);
    // 보관 파일 읽기 실패 시에도 본 파일 사본은 갱신한다(중복 환불은 `limits::refund_once` 가 차단).
    let (mut rows, archive_ok) = match read_archive_rows(&archive) {
        Ok(r) => (r, true),
        Err(_) => (Vec::new(), false),
    };
    // 본 파일·보관 파일의 동일 id 사본을 모두 수집해 일관되게 갱신한다.
    // 모든 사본이 이미 같은 결말이거나 이번 결말을 수용할 수 있을 때만 반영해 상태 충돌을 막는다.
    let hot_hits: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, e)| same(e))
        .map(|(i, _)| i)
        .collect();
    let arch_hits: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.1.as_ref().is_some_and(&same))
        .map(|(i, _)| i)
        .collect();
    let target = crate::confirm::verdict_status(verdict);
    let already = |e: &HistoryEntry| e.checked && e.status == target;
    let accepts = |e: &HistoryEntry| crate::confirm::apply_verdict(&mut e.clone(), verdict).0;
    let copies: Vec<&HistoryEntry> = hot_hits
        .iter()
        .map(|&i| &list[i])
        .chain(arch_hits.iter().filter_map(|&i| rows[i].1.as_ref()))
        .collect();
    if copies.is_empty() || !copies.iter().all(|e| already(e) || accepts(e)) {
        return Ok(false);
    }
    let mut hot_changed = false;
    for &i in &hot_hits {
        hot_changed |= crate::confirm::apply_verdict(&mut list[i], verdict).0;
    }
    if hot_changed {
        write_json(path.clone(), &list)?;
    }
    let mut arch_changed = false;
    for &i in &arch_hits {
        if let Some(e) = rows[i].1.as_mut() {
            if crate::confirm::apply_verdict(e, verdict).0 {
                rows[i].0 = serde_json::to_vec(e).map_err(|e| e.to_string())?;
                arch_changed = true;
            }
        }
    }
    if arch_changed && archive_ok {
        let mut body = Vec::new();
        for (raw, _) in &rows {
            body.extend_from_slice(raw);
            body.push(b'\n');
        }
        crate::store::write_atomic(&archive, &body)?;
    }
    Ok(hot_changed || arch_changed)
}

/// 보관 파일의 원시 바이트와 파싱된 항목 쌍(파싱 불가 줄은 None).
type ArchiveRow = (Vec<u8>, Option<HistoryEntry>);

/// 보관 파일을 바이트 단위로 읽어 줄별 `(원시 바이트, 파싱 결과)` 목록을 반환한다.
/// 멀티바이트 문자가 잘린 줄이 있어도 나머지 줄을 처리하고, 파싱 불가 줄은 원시 바이트 그대로 보존한다.
fn read_archive_rows(path: &std::path::Path) -> Result<Vec<ArchiveRow>, String> {
    let raw = match fs::read(path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    Ok(raw
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            let e = std::str::from_utf8(l)
                .ok()
                .and_then(|t| serde_json::from_str(t).ok());
            (l.to_vec(), e)
        })
        .collect())
}

/// MCP 가 기록한 x402 정산 결과 1건(`nonce` 로 "signed" 내역과 매칭).
#[derive(Deserialize)]
struct Settlement {
    nonce: String,
    tx: String,
    success: bool,
}

fn settlements_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(chain_file("x402_settlements")))
}

/// 정산 1건을 내역 목록에 적용한다("signed" -> "settled"/"settle_failed").
/// 체인 확인이 먼저 "settled" 로 바꾼 항목에 `settle_tx` 가 비어 있으면 해시만 채운다.
fn apply_settlement(list: &mut [HistoryEntry], s: &Settlement) -> bool {
    for e in list.iter_mut() {
        if s.success && e.status == "settled" && e.settle_tx.is_empty() && e.detail == s.nonce {
            e.settle_tx = s.tx.clone();
            return true;
        }
        if e.status == "signed" && e.detail == s.nonce {
            e.status = if s.success {
                "settled"
            } else {
                "settle_failed"
            }
            .into();
            e.settle_tx = s.tx.clone();
            return true;
        }
    }
    false
}

/// 정산 파일을 고유 이름으로 원자적 rename 해 가져오고 미소비 묶음과 함께 읽는다.
/// 반환은 `(정산 목록, 소비 완료 후 삭제할 파일 목록)`.
fn claim_settlements(path: &std::path::Path) -> (Vec<Settlement>, Vec<PathBuf>) {
    let Some(dir) = path.parent().map(PathBuf::from) else {
        return (Vec::new(), Vec::new());
    };
    let stem = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let claim_prefix = format!(".{stem}.claimed.");
    if fs::metadata(path).is_ok() {
        // 초·PID·순번을 조합해 동시 호출이나 같은 초 재시작 시 파일명 충돌을 막는다.
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("{claim_prefix}{}.{}.{n}", now_secs(), std::process::id());
        let _ = fs::rename(path, dir.join(name));
    }
    // 이번에 가져온 묶음과 이전 실패로 남겨 둔 미소비 묶음을 모두 읽는다.
    let mut settlements: Vec<Settlement> = Vec::new();
    let mut consumed: Vec<PathBuf> = Vec::new();
    for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with(&claim_prefix) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(e.path()) else {
            continue;
        };
        // 파싱 실패 파일은 MCP 가 쓰기 중일 수 있으므로 즉시 지우지 않고 60초 경과 후에만 정리한다.
        let Ok(batch) = serde_json::from_str::<Vec<Settlement>>(&raw) else {
            let stale = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(60));
            if stale {
                let _ = fs::remove_file(e.path());
            }
            continue;
        };
        settlements.extend(batch);
        consumed.push(e.path());
    }
    (settlements, consumed)
}

/// MCP 가 기록한 x402 정산 결과를 읽어 각 계정 내역에 반영하고 반영 건수를 반환한다.
/// 정산 파일은 계정 공용이므로 활성 계정부터 확인한 뒤 미매칭 건은 나머지 계정과 보관 파일까지 순회한다.
#[tauri::command]
pub(crate) fn apply_x402_settlements() -> u32 {
    let path = match settlements_path() {
        Ok(p) => p,
        Err(_) => return 0,
    };
    // 잠금 안에서 정산 파일을 먼저 rename 으로 분리해, 반영 도중 MCP 가 추가하는 새 정산이 유실되지 않게 한다.
    let _g = history_guard();
    let (settlements, consumed) = claim_settlements(&path);
    if consumed.is_empty() {
        return 0;
    }
    // 활성 계정을 우선 탐색하고 나머지를 이어서 확인한다.
    let active = crate::wallet::active_account_index();
    let mut indices: Vec<u32> = vec![active];
    if let Ok(w) = crate::wallet::read_encrypted() {
        indices.extend(
            w.accounts()
                .iter()
                .map(|a| a.index)
                .filter(|i| *i != active),
        );
    }
    let all_indices = indices.clone();
    let mut pending: Vec<&Settlement> = settlements.iter().collect();
    let mut applied = 0u32;
    // 읽기·쓰기 실패가 하나라도 있으면 소비 파일을 남겨 다음 폴링에서 재시도한다.
    let mut write_failed = false;
    for index in indices {
        if pending.is_empty() {
            break;
        }
        let Ok(hp) = history_path_for(index) else {
            continue;
        };
        let mut list = read_history_at(&hp);
        if list.is_empty() {
            // 파일이 존재하지만 손상된 경우 정산 묶음을 유지한다.
            if history_unreadable(&hp) {
                write_failed = true;
            }
            continue;
        }
        let before = pending.len();
        pending.retain(|s| !apply_settlement(&mut list, s));
        let hit = (before - pending.len()) as u32;
        if hit > 0 {
            applied += hit;
            if write_json(hp, &list).is_err() {
                write_failed = true;
            }
        }
    }
    // 본 파일에 없는 미매칭 정산은 보관 파일로 밀려난 "signed" 항목에서 찾는다.
    if !pending.is_empty() {
        for index in all_indices {
            if pending.is_empty() {
                break;
            }
            let Ok(hp) = history_path_for(index) else {
                continue;
            };
            match settle_in_archive(&crate::policy::history_archive_path(&hp), &mut pending) {
                Ok(hit) => applied += hit,
                Err(_) => write_failed = true,
            }
        }
    }
    if write_failed {
        return applied;
    }
    for p in consumed {
        let _ = fs::remove_file(p);
    }
    applied
}

/// 보관 파일에서 정산 대상을 찾아 반영하고 원자 교체한다(파싱 불가 줄은 원시 바이트 유지).
fn settle_in_archive(path: &PathBuf, pending: &mut Vec<&Settlement>) -> Result<u32, String> {
    let mut rows = read_archive_rows(path)?;
    let mut hit = 0u32;
    pending.retain(|s| {
        for (raw, entry) in rows.iter_mut() {
            let Some(e) = entry else { continue };
            if apply_settlement(std::slice::from_mut(e), s) {
                if let Ok(new_line) = serde_json::to_vec(e) {
                    *raw = new_line;
                }
                hit += 1;
                return false;
            }
        }
        true
    });
    if hit > 0 {
        let mut body = Vec::new();
        for (raw, _) in &rows {
            body.extend_from_slice(raw);
            body.push(b'\n');
        }
        crate::store::write_atomic(path, &body)?;
    }
    Ok(hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 정산 파일 rename 가져오기 시 연속 쓰기 보존과 읽기 불가 묶음 유지를 검증한다.
    #[test]
    fn settlements_are_claimed_without_loss() {
        let dir = std::env::temp_dir().join(format!("kura-settle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x402_settlements.json");
        let one = |n: &str| format!(r#"[{{"nonce":"{n}","tx":"0x1","success":true}}]"#);

        fs::write(&path, one("A")).unwrap();
        let (s1, c1) = claim_settlements(&path);
        assert_eq!(s1.len(), 1);
        fs::write(&path, one("B")).unwrap();
        let (s2, _) = claim_settlements(&path);
        let nonces: Vec<_> = s2.iter().map(|s| s.nonce.as_str()).collect();
        assert!(nonces.contains(&"A") && nonces.contains(&"B"), "{nonces:?}");
        for p in c1 {
            let _ = fs::remove_file(p);
        }
        // 읽기 불가 항목은 소비 목록에 넣지 않아 삭제되지 않는다.
        let stuck = dir.join(".x402_settlements.json.claimed.0.stuck");
        fs::create_dir_all(&stuck).unwrap();
        let (_, c3) = claim_settlements(&path);
        assert!(!c3.contains(&stuck));
        let _ = fs::remove_dir_all(&dir);
    }

    fn entry(tag: &str) -> HistoryEntry {
        HistoryEntry {
            ts: 0,
            token: "USDC".into(),
            to: "0x0".into(),
            amount: "1".into(),
            status: "sent".into(),
            detail: tag.into(),
            settle_tx: String::new(),
            ..Default::default()
        }
    }

    fn temp_hot(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kura-hist-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("history-8453.json")
    }

    fn tags(list: &[HistoryEntry]) -> Vec<String> {
        list.iter().map(|e| e.detail.clone()).collect()
    }

    // durable 기록의 두 오류(NotWritten / InPlace)가 본 파일 반영 여부를 정확히 구분한다.
    #[test]
    fn durable_record_failures_say_where_the_row_is() {
        use crate::store::fault::{next, Fail};
        let hot = temp_hot("durable");
        record_at(&hot, entry("old"), 10).unwrap();
        next(Fail::NotWritten);
        assert!(matches!(record_at_with(&hot, entry("a"), 10, true), Err(RecordError::NotWritten(_))));
        assert_eq!(tags(&read_history_at(&hot)), ["old"]);
        next(Fail::NotDurable);
        assert!(matches!(record_at_with(&hot, entry("b"), 10, true), Err(RecordError::InPlace(_))));
        assert_eq!(tags(&read_history_at(&hot)), ["b", "old"]);
        // 일반 쓰기는 durable 오류 주입을 소비하지 않는다.
        next(Fail::NotWritten);
        record_at(&hot, entry("c"), 10).unwrap();
        assert!(record_at_with(&hot, entry("d"), 10, true).is_err());
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // forget_recent 가 지정한 id 의 메모리 사본만 제거한다.
    #[test]
    fn forget_recent_drops_only_that_id() {
        let mut a = entry("a");
        a.id = "kura80-forget-a".into();
        a.ts = now_secs();
        let mut b = a.clone();
        b.id = "kura80-forget-b".into();
        remember_recent(&a);
        remember_recent(&b);
        forget_recent(&a.id);
        let ids: Vec<_> = recent_in_memory().into_iter().map(|e| e.id).collect();
        assert!(!ids.contains(&a.id) && ids.contains(&b.id), "{ids:?}");
        forget_recent(&b.id);
    }

    // 선기록한 "unknown" 줄은 본 파일·보관 파일 모두에서 한 번만 최종 상태로 갱신된다.
    #[test]
    fn pending_entry_is_finished_only_while_unknown() {
        let hot = temp_hot("pending");
        let mut p = entry("0xhash");
        p.status = "unknown".into();
        p.id = "j1".into();
        record_at(&hot, p, 10).unwrap();
        assert!(finish_at(&hot, "j1", "sent", "0xhash").unwrap());
        let list = read_history_at(&hot);
        assert_eq!((list.len(), list[0].status.as_str()), (1, "sent"));
        assert!(!finish_at(&hot, "j1", "failed", "x").unwrap());
        assert_eq!(read_history_at(&hot)[0].status, "sent");
        assert!(!finish_at(&hot, "nope", "sent", "h").unwrap());
        // 보관 파일로 밀려난 "unknown" 항목도 동일하게 갱신된다.
        let mut q = entry("0xq");
        q.status = "unknown".into();
        q.id = "j2".into();
        record_at(&hot, q, 1).unwrap();
        record_at(&hot, entry("newer"), 1).unwrap();
        assert!(finish_at(&hot, "j2", "failed", "x").unwrap());
        let archive = crate::policy::history_archive_path(&hot);
        let arch = crate::policy::read_history_archive(&archive);
        let j2: Vec<_> = arch.iter().filter(|e| e.id == "j2").collect();
        assert_eq!((j2.len(), j2[0].status.as_str(), j2[0].detail.as_str()), (1, "failed", "x"));
        assert_eq!(tags(&read_history_at(&hot)), ["newer"]);
        assert!(!finish_at(&hot, "j2", "sent", "y").unwrap());
        assert!(pending_settled_elsewhere(&hot, "j2"));
        assert!(!pending_settled_elsewhere(&hot, "never"));
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 상한을 초과한 기록은 보관 파일로 이동해 손실 없이 최신순으로 이어 읽힌다.
    #[test]
    fn overflow_moves_to_archive_without_loss() {
        let hot = temp_hot("overflow");
        for i in 0..7 {
            record_at(&hot, entry(&i.to_string()), 3).unwrap();
        }
        assert_eq!(tags(&read_history_at(&hot)), ["6", "5", "4"]);
        let raw = fs::read_to_string(crate::policy::history_archive_path(&hot)).unwrap();
        assert_eq!(raw.lines().count(), 4, "{raw}");
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 100, "")),
            ["6", "5", "4", "3", "2", "1", "0"]
        );
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 2, "")),
            ["6", "5"]
        );
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 5, "")),
            ["6", "5", "4", "3", "2"]
        );
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 보관 덧붙이기 후 본 파일 저장 전 크래시나 반쪽 줄 뒤에서도 중복·파손 없이 이어 쓴다.
    #[test]
    fn crash_between_append_and_write_does_not_duplicate() {
        let hot = temp_hot("crash");
        for i in 0..4 {
            record_at(&hot, entry(&i.to_string()), 3).unwrap();
        }
        let archive = crate::policy::history_archive_path(&hot);
        let mut raw = fs::read_to_string(&archive).unwrap();
        raw.push_str(&serde_json::to_string(&entry("1")).unwrap());
        raw.push('\n');
        fs::write(&archive, &raw).unwrap();
        record_at(&hot, entry("4"), 3).unwrap();
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 100, "")),
            ["4", "3", "2", "1", "0"]
        );
        // 개행 없이 끝난 반쪽 줄 뒤에 덧붙여도 새 줄이 정상 파싱된다.
        let mut raw = fs::read_to_string(&archive).unwrap();
        raw.push_str(r#"{"ts":0,"tok"#);
        fs::write(&archive, &raw).unwrap();
        record_at(&hot, entry("5"), 3).unwrap();
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 100, "")),
            ["5", "4", "3", "2", "1", "0"]
        );
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 다건 이동 중 크래시와 256KB 끝 읽기 UTF-8 경계 절단 상황에서도 중복 없이 이어 쓴다.
    #[test]
    fn multi_evict_crash_does_not_duplicate() {
        // 1~3바이트 패딩으로 3바이트 UTF-8 문자 경계 절단 위상을 모두 덮는다.
        for pad in ["x", "xx", "xxx"] {
            let hot = temp_hot(&format!("multi{}", pad.len()));
            let e = |t: &str| entry(&format!("{t} 한글 사유"));
            let list: Vec<HistoryEntry> = ["4", "3", "2", "1", "0"].iter().map(|t| e(t)).collect();
            write_json(hot.clone(), &list).unwrap();
            let archive = crate::policy::history_archive_path(&hot);
            let mut raw =
                serde_json::to_string(&entry(&format!("f {}", "가".repeat(90_000)))).unwrap();
            raw.push_str(pad);
            raw.push('\n');
            for t in ["0", "1", "2"] {
                raw.push_str(&serde_json::to_string(&e(t)).unwrap());
                raw.push('\n');
            }
            fs::write(&archive, raw).unwrap();
            record_at(&hot, e("5"), 2).unwrap();
            let got: Vec<String> = crate::policy::read_sent_history(&hot, 100, "")
                .iter()
                .map(|x| x.detail.split(' ').next().unwrap().to_string())
                .collect();
            assert_eq!(got, ["5", "4", "3", "2", "1", "0"], "pad {pad}");
            let _ = fs::remove_dir_all(hot.parent().unwrap());
        }
    }

    // 보관 파일로 밀려난 기록에도 체인 확인 결과가 반영되며 깨진 UTF-8 줄은 원시 바이트로 유지된다.
    #[test]
    fn confirmation_reaches_archive_past_a_broken_line() {
        use crate::confirm::Verdict;
        let hot = temp_hot("confirm-archive");
        let archive = crate::policy::history_archive_path(&hot);
        let mut sent = entry("0xhash");
        sent.id = new_record_id();
        record_at(&hot, sent.clone(), 2).unwrap();
        fs::write(&archive, [0xEA, 0xB0, b'\n']).unwrap();
        for i in 0..3 {
            let mut e = entry(&i.to_string());
            e.id = new_record_id();
            record_at(&hot, e, 2).unwrap();
        }
        assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        let e = crate::policy::read_history_archive(&archive)
            .into_iter()
            .find(|e| e.id == sent.id)
            .unwrap();
        assert_eq!((e.status.as_str(), e.checked), ("reverted", true));
        assert!(fs::read(&archive)
            .unwrap()
            .starts_with(&[0xEA, 0xB0, b'\n']));
        assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 본 파일·보관 파일에 나뉜 동일 id 사본의 체인 확인 수렴 및 충돌 차단 규칙을 검증한다.
    #[test]
    fn split_copies_converge_without_contradiction() {
        use crate::confirm::Verdict;
        let hot = temp_hot("confirm-copies");
        let archive = crate::policy::history_archive_path(&hot);
        let line = |e: &HistoryEntry| format!("{}\n", serde_json::to_string(e).unwrap());
        let mut sent = entry("0xhash");
        sent.id = new_record_id();
        let mut done = sent.clone();
        done.status = "reverted".into();
        done.checked = true;
        // 보관 사본이 이미 같은 결말이면 본 파일 사본만 맞춘다.
        write_json(hot.clone(), &vec![sent.clone()]).unwrap();
        fs::write(&archive, line(&done)).unwrap();
        assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        assert_eq!(read_history_at(&hot)[0].status, "reverted");
        assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        // 다른 결말로 확인된 사본이 있으면 반영하지 않는다.
        write_json(hot.clone(), &vec![sent.clone()]).unwrap();
        let mut other = sent.clone();
        other.checked = true;
        fs::write(&archive, line(&other)).unwrap();
        assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        assert_eq!(read_history_at(&hot)[0].status, "sent");
        // 둘 다 미확인이면 양쪽 모두 갱신한다.
        fs::write(&archive, line(&sent)).unwrap();
        assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        assert!(read_history_at(&hot)[0].checked);
        assert!(crate::policy::read_history_archive(&archive)[0].checked);
        // 보관 파일을 읽지 못해도 본 파일 사본은 갱신한다.
        write_json(hot.clone(), &vec![sent.clone()]).unwrap();
        fs::remove_file(&archive).unwrap();
        fs::create_dir_all(&archive).unwrap();
        assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
        assert_eq!(read_history_at(&hot)[0].status, "reverted");
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 보관 파일 끝부분 읽기가 시간 창 전체를 덮는지 경계 조건을 검증한다.
    #[test]
    fn archive_tail_must_cover_window() {
        let at = |ts: u64| HistoryEntry {
            ts,
            ..Default::default()
        };
        let now = 10_000;
        assert!(archive_covers_window(&[], true, now, 600));
        assert!(!archive_covers_window(&[at(now - 100), at(now - 5)], false, now, 600));
        assert!(!archive_covers_window(&[], false, now, 600));
        assert!(!archive_covers_window(&[at(now - 600), at(now - 5)], false, now, 600));
        assert!(archive_covers_window(&[at(now - 601), at(now - 5)], false, now, 600));
    }

    // archive_tail_checked 가 파일 없음·읽기 실패·손상 줄·256KB 절단 첫 줄을 정확히 구분한다.
    #[test]
    fn archive_tail_checked_separates_missing_from_unreadable() {
        let dir = std::env::temp_dir().join(format!("kura-archive-{}-{}", std::process::id(), now_secs()));
        fs::create_dir_all(&dir).unwrap();
        let (v, whole) = archive_tail_checked(&dir.join("none.jsonl")).unwrap();
        assert!(v.is_empty() && whole);
        let blocked = dir.join("blocked.jsonl");
        fs::create_dir_all(&blocked).unwrap();
        assert!(archive_tail_checked(&blocked).is_err());
        let small = dir.join("small.jsonl");
        let one = HistoryEntry {
            ts: 1,
            status: "sent".into(),
            ..Default::default()
        };
        fs::write(&small, format!("{}\n", serde_json::to_string(&one).unwrap())).unwrap();
        let (v, whole) = archive_tail_checked(&small).unwrap();
        assert_eq!(v.len(), 1);
        assert!(whole);
        // 손상 줄은 엄격 읽기(archive_tail_checked)에서만 오류.
        let line = serde_json::to_string(&one).unwrap();
        let broken = dir.join("broken.jsonl");
        fs::write(&broken, format!("{line}\n{{\"ts\":2,\"sta\n{line}\n")).unwrap();
        assert!(archive_tail_checked(&broken).is_err());
        assert_eq!(archive_tail(&broken).len(), 2);
        fs::write(&broken, format!("{{\"ts\"\n{line}\n")).unwrap();
        assert!(archive_tail_checked(&broken).is_err());
        // 256KB 절단 경계의 첫 줄은 반쪽 줄로 허용.
        let big = dir.join("big.jsonl");
        let mut body = String::new();
        while body.len() < 300 * 1024 {
            body.push_str(&line);
            body.push('\n');
        }
        fs::write(&big, &body).unwrap();
        let (v, whole) = archive_tail_checked(&big).unwrap();
        assert!(!whole && !v.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    // 10분 창 내 동일 결제 판정(상태·주소 대소문자·금액 수치·파싱 불가 금액 보수 처리)을 검증한다.
    #[test]
    fn same_payment_within_window() {
        let parse = |a: &str| crate::limits::parse_usdc_nonneg(a, 6).ok();
        let rec = |ts: u64, status: &str, to: &str, amount: &str| HistoryEntry {
            ts,
            token: "USDC".into(),
            to: to.into(),
            amount: amount.into(),
            status: status.into(),
            ..Default::default()
        };
        let now = 10_000;
        let hit = |list: &[HistoryEntry], amount: &str| {
            last_same_payment(list, "USDC", "0xAbC", amount, now, 600, parse)
        };
        assert_eq!(
            hit(&[rec(now - 30, "sent", "0xabc", "0.01")], "0.010"),
            Some(30)
        );
        for s in ["signed", "settled", "unknown", "settle_failed"] {
            assert_eq!(
                hit(&[rec(now - 5, s, "0xabc", "0.01")], "0.01"),
                Some(5),
                "{s}"
            );
        }
        for s in [
            "blocked",
            "failed",
            "reverted",
            "expired",
            "received",
        ] {
            assert_eq!(
                hit(&[rec(now - 5, s, "0xabc", "0.01")], "0.01"),
                None,
                "{s}"
            );
        }
        assert_eq!(
            hit(&[rec(now - 601, "sent", "0xabc", "0.01")], "0.01"),
            None
        );
        assert_eq!(
            hit(&[rec(now - 600, "sent", "0xabc", "0.01")], "0.01"),
            Some(600)
        );
        assert_eq!(hit(&[rec(now - 5, "sent", "0xabc", "0.02")], "0.01"), None);
        assert_eq!(hit(&[rec(now - 5, "sent", "0xabc", "abc")], "0.01"), Some(5));
        assert_eq!(hit(&[rec(now - 5, "sent", "0xabd", "0.01")], "0.01"), None);
        let mut eth = rec(now - 5, "sent", "0xabc", "0.01");
        eth.token = "ETH".into();
        assert_eq!(hit(&[eth], "0.01"), None);
        assert_eq!(
            hit(
                &[
                    rec(now - 400, "sent", "0xabc", "0.01"),
                    rec(now - 90, "unknown", "0xABC", "0.01")
                ],
                "0.01"
            ),
            Some(90)
        );
    }

    // 고유 id 가 있는 동일 필드 연속 기록은 보관 파일 중복 제거에서 건너뛰지 않는다.
    #[test]
    fn identical_records_with_ids_are_not_skipped() {
        let hot = temp_hot("same");
        let same = || {
            let mut e = entry("같은 사유");
            e.id = new_record_id();
            e
        };
        for _ in 0..6 {
            record_at(&hot, same(), 2).unwrap();
        }
        assert_eq!(crate::policy::read_sent_history(&hot, 100, "").len(), 6);
        let old = temp_hot("same-old");
        for _ in 0..6 {
            record_at(&old, entry("같은 사유"), 2).unwrap();
        }
        assert!(crate::policy::read_sent_history(&old, 100, "").len() < 6);
        let _ = fs::remove_dir_all(hot.parent().unwrap());
        let _ = fs::remove_dir_all(old.parent().unwrap());
    }

    // 소유 주소가 다른 기록은 숨기고 소유자가 빈 구기록은 유지한다(대소문자 무시).
    #[test]
    fn other_owners_records_are_hidden() {
        let hot = temp_hot("owner");
        let by = |tag: &str, from: &str| {
            let mut e = entry(tag);
            e.from = from.into();
            e.id = new_record_id();
            e
        };
        record_at(&hot, by("old-seed", "0xAAAA"), 2).unwrap();
        record_at(&hot, by("legacy", ""), 2).unwrap();
        record_at(&hot, by("mine-1", "0xbbbb"), 2).unwrap();
        record_at(&hot, by("mine-2", "0xBBBB"), 2).unwrap();
        assert_eq!(
            tags(&crate::policy::read_sent_history(&hot, 100, "0xBbBb")),
            ["mine-2", "mine-1", "legacy"]
        );
        assert_eq!(crate::policy::read_sent_history(&hot, 100, "").len(), 4);
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 최근 10분 내 손상 내역 파일이 격리됐으면 중복 검사에서 사람 승인을 요구한다.
    #[test]
    fn recently_set_aside_history_needs_a_human() {
        let hot = temp_hot("aside");
        let dir = hot.parent().unwrap().to_path_buf();
        let stem = hot.file_stem().unwrap().to_string_lossy().into_owned();
        let now = 100_000;
        assert!(!set_aside_recently(&hot, now, 600));
        fs::write(dir.join(format!("{stem}.broken.{}.json", now - 700)), "x").unwrap();
        assert!(!set_aside_recently(&hot, now, 600));
        fs::write(dir.join(format!("{stem}.broken.{}.json", now - 30)), "x").unwrap();
        assert!(set_aside_recently(&hot, now, 600));
        let _ = fs::remove_dir_all(&dir);
    }

    // 손상된 본 파일은 덮어쓰지 않고 `.broken.` 파일로 격리한 뒤 새로 시작한다.
    #[test]
    fn broken_history_is_set_aside_not_overwritten() {
        let hot = temp_hot("broken");
        fs::write(&hot, "[{\"ts\":1,").unwrap();
        record_at(&hot, entry("new"), 3).unwrap();
        assert_eq!(tags(&read_history_at(&hot)), ["new"]);
        let aside: Vec<_> = fs::read_dir(hot.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".broken."))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read_to_string(aside[0].path()).unwrap(), "[{\"ts\":1,");
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 보관 파일로 이동한 "signed" 항목에도 x402 정산이 반영된다.
    #[test]
    fn settlement_reaches_archived_signed_entry() {
        let hot = temp_hot("settle-archive");
        let mut signed = entry("0xnonce");
        signed.status = "signed".into();
        record_at(&hot, signed, 2).unwrap();
        for i in 0..3 {
            record_at(&hot, entry(&i.to_string()), 2).unwrap();
        }
        let archive = crate::policy::history_archive_path(&hot);
        let s = Settlement {
            nonce: "0xnonce".into(),
            tx: "0xsettle".into(),
            success: true,
        };
        let mut pending = vec![&s];
        assert_eq!(settle_in_archive(&archive, &mut pending).unwrap(), 1);
        assert!(pending.is_empty());
        let all = crate::policy::read_sent_history(&hot, 100, "");
        let got = all.iter().find(|e| e.detail == "0xnonce").unwrap();
        assert_eq!(
            (got.status.as_str(), got.settle_tx.as_str()),
            ("settled", "0xsettle")
        );
        assert_eq!(all.len(), 4);
        let none = hot.with_file_name("nope.archive.jsonl");
        assert_eq!(settle_in_archive(&none, &mut vec![&s]).unwrap(), 0);
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 보관 파일 쓰기 실패 시 초과 항목을 버리지 않고 본 파일에 유지한다.
    #[test]
    fn archive_failure_keeps_everything_in_hot() {
        let hot = temp_hot("nofail");
        fs::create_dir_all(crate::policy::history_archive_path(&hot)).unwrap();
        for i in 0..5 {
            record_at(&hot, entry(&i.to_string()), 3).unwrap();
        }
        assert_eq!(tags(&read_history_at(&hot)), ["4", "3", "2", "1", "0"]);
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }

    // 거래 내역 항목 JSON 직렬화·역직렬화 왕복을 검증한다.
    #[test]
    fn history_entry_roundtrip() {
        let e = HistoryEntry {
            ts: 123,
            token: "ETH".into(),
            to: "0xabc".into(),
            amount: "0.01".into(),
            status: "blocked".into(),
            detail: "긴급 잠금".into(),
            settle_tx: String::new(),
            ..Default::default()
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: HistoryEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back.ts, 123);
        assert_eq!(back.status, "blocked");
        assert_eq!(back.detail, "긴급 잠금");
    }

    // settle_tx 필드가 없는 구버전 내역 JSON 이 무손실 로드된다.
    #[test]
    fn old_history_without_settle_tx_loads() {
        let old = r#"{"ts":1,"token":"USDC","to":"0xabc","amount":"0.01","status":"signed","detail":"0xnonce"}"#;
        let e: HistoryEntry = serde_json::from_str(old).unwrap();
        assert_eq!(e.status, "signed");
        assert_eq!(e.settle_tx, "");
    }

    // x402 정산이 매칭되는 "signed" 항목만 한 번 갱신한다.
    #[test]
    fn apply_settlement_updates_matching_signed_entry() {
        let mut list = vec![
            HistoryEntry {
                ts: 1,
                token: "USDC".into(),
                to: "0xpay".into(),
                amount: "0.01".into(),
                status: "signed".into(),
                detail: "0xNONCE".into(),
                settle_tx: String::new(),
                ..Default::default()
            },
            HistoryEntry {
                ts: 2,
                token: "USDC".into(),
                to: "0xother".into(),
                amount: "0.5".into(),
                status: "sent".into(),
                detail: "0xtxhash".into(),
                settle_tx: String::new(),
                ..Default::default()
            },
        ];
        let ok = Settlement {
            nonce: "0xNONCE".into(),
            tx: "0xSETTLE".into(),
            success: true,
        };
        assert!(apply_settlement(&mut list, &ok));
        assert_eq!(list[0].status, "settled");
        assert_eq!(list[0].settle_tx, "0xSETTLE");
        assert_eq!(list[1].status, "sent");

        assert!(!apply_settlement(&mut list, &ok));

        let miss = Settlement {
            nonce: "0xZZZ".into(),
            tx: "0xT".into(),
            success: true,
        };
        assert!(!apply_settlement(&mut list, &miss));

        let mut list2 = vec![HistoryEntry {
            ts: 1,
            token: "USDC".into(),
            to: "0xpay".into(),
            amount: "0.01".into(),
            status: "signed".into(),
            detail: "0xN2".into(),
            settle_tx: String::new(),
            ..Default::default()
        }];
        let fail = Settlement {
            nonce: "0xN2".into(),
            tx: "0xT2".into(),
            success: false,
        };
        assert!(apply_settlement(&mut list2, &fail));
        assert_eq!(list2[0].status, "settle_failed");
    }

    // history_unreadable 은 파일이 존재하고 손상된 경우에만 true 를 반환한다.
    #[test]
    fn history_unreadable_only_when_present_and_broken() {
        let dir = std::env::temp_dir().join(format!("kura-hist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("history.json");
        assert!(!history_unreadable(&p));
        fs::write(&p, "[]").unwrap();
        assert!(!history_unreadable(&p));
        fs::write(&p, "[{ 반쪽").unwrap();
        assert!(history_unreadable(&p));
        let _ = fs::remove_dir_all(&dir);
    }

    // 내역 출력 시 detail 에 남아 있는 RPC URL 과 API 키가 `[RPC]` 로 마스킹된다.
    #[test]
    fn get_history_redacts_leaked_url_in_detail() {
        let list = vec![HistoryEntry {
            ts: 1,
            token: "ETH".into(),
            to: "0xabc".into(),
            amount: "0".into(),
            status: "failed".into(),
            detail: "RPC 연결 실패: https://base.alchemy.com/v2/LEAKEDKEY".into(),
            settle_tx: String::new(),
            ..Default::default()
        }];
        let out = redact_details(list);
        assert!(
            !out[0].detail.contains("LEAKEDKEY"),
            "키가 남음: {}",
            out[0].detail
        );
        assert_eq!(out[0].detail, "RPC 연결 실패: [RPC]");
    }
}
