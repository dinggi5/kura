// 온체인 결말 확인(`confirm`) 결과 반영 및 MCP x402 정산 파일 소비·반영.

use super::archive::{
    archive_tail, read_archive_rows, read_history_at, read_history_checked, HistoryRead,
};
use super::{history_guard, history_path_for, HistoryEntry};
use crate::chain::chain_file;
use crate::store::{jigap_dir, now_secs, write_json};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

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
pub(super) fn confirm_at(
    path: &Path,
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
        write_json(path.to_path_buf(), &list)?;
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

/// MCP 가 기록한 x402 정산 결과 1건(`nonce` 로 "signed" 내역과 매칭).
#[derive(Deserialize)]
pub(super) struct Settlement {
    pub(super) nonce: String,
    pub(super) tx: String,
    pub(super) success: bool,
}

fn settlements_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(chain_file("x402_settlements")))
}

/// 정산 1건을 내역 목록에 적용한다("signed" -> "settled"/"settle_failed").
/// 체인 확인이 먼저 "settled" 로 바꾼 항목에 `settle_tx` 가 비어 있으면 해시만 채운다.
pub(super) fn apply_settlement(list: &mut [HistoryEntry], s: &Settlement) -> bool {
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
pub(super) fn claim_settlements(path: &std::path::Path) -> (Vec<Settlement>, Vec<PathBuf>) {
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

/// 정산 파일을 가져와 `indices` 순으로 본 파일·보관 파일에 반영한다(호출자가 `history_guard` 보유).
/// 읽기·쓰기 실패가 있거나, 계정 열거·경로 계산 실패로 탐색이 불완전한 상태에서 미매칭 정산이 남으면
/// 소비 파일을 유지해 다음 폴링에서 재시도한다.
pub(super) fn apply_settlements_in(
    settlements_path: &Path,
    indices: &[u32],
    accounts_incomplete: bool,
    path_for: impl Fn(u32) -> Result<PathBuf, String>,
) -> u32 {
    let (settlements, consumed) = claim_settlements(settlements_path);
    if consumed.is_empty() {
        return 0;
    }
    let mut pending: Vec<&Settlement> = settlements.iter().collect();
    let mut applied = 0u32;
    let mut write_failed = false;
    let mut scan_incomplete = accounts_incomplete;
    for &index in indices {
        if pending.is_empty() {
            break;
        }
        let Ok(hp) = path_for(index) else {
            scan_incomplete = true;
            continue;
        };
        let mut list = match read_history_checked(&hp) {
            HistoryRead::Loaded(list) => list,
            HistoryRead::Missing => continue,
            HistoryRead::Unreadable => {
                write_failed = true;
                continue;
            }
        };
        if list.is_empty() {
            continue;
        }
        let before = pending.len();
        pending.retain(|s| !apply_settlement(&mut list, s));
        let hit = (before - pending.len()) as u32;
        if hit > 0 {
            if write_json(hp, &list).is_ok() {
                applied += hit;
            } else {
                write_failed = true;
            }
        }
    }
    // 본 파일에 없는 미매칭 정산은 보관 파일로 밀려난 "signed" 항목에서 찾는다.
    if !pending.is_empty() {
        for &index in indices {
            if pending.is_empty() {
                break;
            }
            let Ok(hp) = path_for(index) else {
                scan_incomplete = true;
                continue;
            };
            match settle_in_archive(&crate::policy::history_archive_path(&hp), &mut pending) {
                Ok(hit) => applied += hit,
                Err(_) => write_failed = true,
            }
        }
    }
    if write_failed || (scan_incomplete && !pending.is_empty()) {
        return applied;
    }
    for p in consumed {
        let _ = fs::remove_file(p);
    }
    applied
}

/// MCP 가 기록한 x402 정산 결과를 읽어 각 계정 내역에 반영하고 반영 건수를 반환한다.
/// 정산 파일은 계정 공용이므로 활성 계정부터 확인한 뒤 미매칭 건은 나머지 계정과 보관 파일까지 순회한다.
#[tauri::command]
pub(crate) fn apply_x402_settlements() -> u32 {
    let Ok(path) = settlements_path() else {
        return 0;
    };
    // 잠금 안에서 정산 파일을 먼저 rename 으로 분리해, 반영 도중 MCP 가 추가하는 새 정산이 유실되지 않게 한다.
    let _g = history_guard();
    // 활성 계정을 우선 탐색하고 나머지를 이어서 확인한다.
    let active = crate::wallet::active_account_index();
    let mut indices: Vec<u32> = vec![active];
    let accounts_incomplete = match crate::wallet::read_encrypted() {
        Ok(w) => {
            indices.extend(
                w.accounts()
                    .iter()
                    .map(|a| a.index)
                    .filter(|i| *i != active),
            );
            false
        }
        Err(_) => true,
    };
    apply_settlements_in(&path, &indices, accounts_incomplete, history_path_for)
}

/// 보관 파일에서 정산 대상을 찾아 반영하고 원자 교체한다(파싱 불가 줄은 원시 바이트 유지).
pub(super) fn settle_in_archive(
    path: &PathBuf,
    pending: &mut Vec<&Settlement>,
) -> Result<u32, String> {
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
