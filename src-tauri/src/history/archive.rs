// 거래 내역 본 파일·보관 파일(JSONL) 입출력과 손상 판정·넘침 이동.

use super::HistoryEntry;
use std::fs;
use std::path::Path;

/// 본 내역 파일 단일 읽기 결과(파일 없음·정상·읽기/파싱 실패를 구분).
#[derive(Debug, PartialEq)]
pub(super) enum HistoryRead {
    Missing,
    Loaded(Vec<HistoryEntry>),
    Unreadable,
}

/// 본 내역 파일을 한 번만 읽어 존재 여부와 파싱 결과를 함께 반환한다.
pub(super) fn read_history_checked(path: &Path) -> HistoryRead {
    match fs::read_to_string(path) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(list) => HistoryRead::Loaded(list),
            Err(_) => HistoryRead::Unreadable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HistoryRead::Missing,
        Err(_) => HistoryRead::Unreadable,
    }
}

pub(super) fn read_history_at(path: &Path) -> Vec<HistoryEntry> {
    match read_history_checked(path) {
        HistoryRead::Loaded(list) => list,
        HistoryRead::Missing | HistoryRead::Unreadable => Vec::new(),
    }
}

/// 새 항목을 맨 앞에 추가하고 상한(`cap`)을 넘긴 오래된 항목을 분리한다.
pub(super) fn with_entry(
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
/// 바이트 경계에서 잘린 첫 행만 건너뛴다.
pub(super) fn archive_tail(path: &std::path::Path) -> Vec<HistoryEntry> {
    read_archive_tail(path, false)
        .map(|(v, _)| v)
        .unwrap_or_default()
}

/// `archive_tail` 의 엄격 버전. 반환은 `(목록, 파일 전체 읽기 여부)` 다.
/// 자율 결제 중복 검사는 읽기 실패나 깨진 줄(256KB 경계로 잘린 첫 줄 제외)을 오류로 반환해
/// 확인 불가 상태를 "중복 없음"으로 오판하지 않게 한다.
pub(super) fn archive_tail_checked(
    path: &std::path::Path,
) -> Result<(Vec<HistoryEntry>, bool), ()> {
    read_archive_tail(path, true)
}

fn read_archive_tail(
    path: &std::path::Path,
    strict: bool,
) -> Result<(Vec<HistoryEntry>, bool), ()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(_) => return Err(()),
    };
    let len = f.metadata().map_err(|_| ())?.len();
    let start = len.saturating_sub(256 * 1024);
    // 직전 바이트가 개행이면 첫 행도 완전한 행이므로 손상을 무시하지 않는다.
    f.seek(SeekFrom::Start(start.saturating_sub(1)))
        .map_err(|_| ())?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(|_| ())?;
    let mut lines = bytes.split(|b| *b == b'\n');
    if start > 0 {
        lines.next();
    }
    let mut list = Vec::new();
    for line in lines {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(e) => list.push(e),
            Err(_) if !strict => {}
            Err(_) => return Err(()),
        }
    }
    Ok((list, start == 0))
}

/// 밀려난 기록을 보관 파일 끝에 한 번의 쓰기와 fsync 로 덧붙인다.
/// 직전 쓰기가 개행 없이 중단됐으면 개행을 먼저 넣어 새 줄이 반쪽 줄에 붙지 않게 한다.
pub(super) fn append_archive(
    path: &std::path::Path,
    evicted: &[HistoryEntry],
) -> Result<(), String> {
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

/// 보관 파일의 원시 바이트와 파싱된 항목 쌍(파싱 불가 줄은 None).
pub(super) type ArchiveRow = (Vec<u8>, Option<HistoryEntry>);

/// 보관 파일을 바이트 단위로 읽어 줄별 `(원시 바이트, 파싱 결과)` 목록을 반환한다.
/// 멀티바이트 문자가 잘린 줄이 있어도 나머지 줄을 처리하고, 파싱 불가 줄은 원시 바이트 그대로 보존한다.
pub(super) fn read_archive_rows(path: &std::path::Path) -> Result<Vec<ArchiveRow>, String> {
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

/// 보안 검사에서는 누락된 파일만 빈 목록으로 취급한다. 깨진 행이나 I/O 오류는 전파한다.
pub(super) fn read_archive_checked(path: &Path) -> std::io::Result<Vec<HistoryEntry>> {
    use std::io::{BufRead, BufReader, ErrorKind};
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut entries = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if !line.trim().is_empty() {
            entries.push(
                serde_json::from_str(&line)
                    .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))?,
            );
        }
    }
    Ok(entries)
}
