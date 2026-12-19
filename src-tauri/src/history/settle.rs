// 온체인 결말 확인(`confirm`) 결과 반영 및 MCP x402 정산 파일 소비·반영.

use super::archive::{
    archive_tail, read_archive_rows, read_history_at, read_history_checked, HistoryRead,
};
use super::pending::{
    claim_settlements, has_settlements, PendingSettlement as Settlement, PendingStore, Retry,
};
use super::{history_guard, history_path_for, HistoryEntry};
use crate::chain::{active_chain, chain_file_name};
use crate::policy::{account_file_name, history_archive_path, Account};
use crate::store::{jigap_dir, now_secs, write_json};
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
    let target = crate::confirm::verdict_status(&verdict);
    let already = |e: &HistoryEntry| e.checked && e.status == target;
    let accepts = |e: &HistoryEntry| crate::confirm::apply_verdict(&mut e.clone(), &verdict).0;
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
        hot_changed |= crate::confirm::apply_verdict(&mut list[i], &verdict).0;
    }
    if hot_changed {
        write_json(path.to_path_buf(), &list)?;
    }
    let mut arch_changed = false;
    for &i in &arch_hits {
        if let Some(e) = rows[i].1.as_mut() {
            if crate::confirm::apply_verdict(e, &verdict).0 {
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

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ApplyResult {
    Changed,
    AlreadyApplied,
    Unmatched,
    Conflict,
}

#[derive(Clone, Copy)]
pub(super) struct Scope<'a> {
    pub root: &'a str,
    pub address: &'a str,
}

impl Scope<'_> {
    fn matches(self, e: &HistoryEntry, s: &Settlement) -> bool {
        let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
        e.detail.eq_ignore_ascii_case(&s.nonce)
            && !s.nonce.is_empty()
            && e.token == "USDC"
            && matches!(
                e.status.as_str(),
                "signed" | "settled" | "settle_failed" | "expired" | "canceled"
            )
            && (e.from.is_empty() || same(&e.from, self.address))
            && e.spend_owner.as_deref().is_none_or(|o| same(o, self.root))
            && s.authorizer.as_deref().is_none_or(|a| same(a, &e.from))
            && s.root_owner.as_deref().is_none_or(|o| {
                same(o, self.root) && (e.spend_owner.is_some() || !e.from.is_empty())
            })
    }
}

pub(super) fn apply_settlement(
    list: &mut [HistoryEntry],
    s: &Settlement,
    scope: Scope<'_>,
) -> ApplyResult {
    let Some(e) = list.iter_mut().find(|e| scope.matches(e, s)) else {
        return ApplyResult::Unmatched;
    };
    let status = if s.success {
        "settled"
    } else {
        "settle_failed"
    };
    if e.status == status && e.settle_tx.eq_ignore_ascii_case(&s.tx) {
        return ApplyResult::AlreadyApplied;
    }
    // 판매자 보고로 온체인 결말이나 앞서 받은 거래 해시를 덮어쓰지 않는다.
    if e.checked || (e.status != "signed" && !(e.status == status && e.settle_tx.is_empty())) {
        return ApplyResult::Conflict;
    }
    e.status = status.into();
    e.settle_tx.clone_from(&s.tx);
    if s.success {
        super::receipt::attach(e, s.receipt.as_ref());
    }
    ApplyResult::Changed
}

// 내역 저장에 실패하면 대기 목록을 그대로 다시 저장한다.
fn apply_reports(
    pending: &[Settlement],
    mut apply: impl FnMut(&Settlement) -> ApplyResult,
) -> (u32, Vec<bool>) {
    let mut hit = 0;
    let keep = pending
        .iter()
        .map(|s| match apply(s) {
            ApplyResult::Unmatched => true,
            ApplyResult::Changed => {
                hit += 1;
                false
            }
            ApplyResult::AlreadyApplied | ApplyResult::Conflict => false,
        })
        .collect();
    (hit, keep)
}

fn retain_unmatched(pending: &mut Vec<Settlement>, keep: Vec<bool>) {
    let mut keep = keep.into_iter();
    pending.retain(|_| keep.next().unwrap());
}

pub(super) fn settle_in_archive(
    path: &PathBuf,
    pending: &mut Vec<Settlement>,
    scope: Scope<'_>,
) -> Result<u32, String> {
    let mut rows = read_archive_rows(path)?;
    let mut changed = Vec::new();
    let (hit, keep) = apply_reports(pending, |s| {
        for (i, (_, entry)) in rows.iter_mut().enumerate() {
            let Some(e) = entry else { continue };
            let result = apply_settlement(std::slice::from_mut(e), s, scope);
            if result == ApplyResult::Changed {
                changed.push(i);
            }
            if result != ApplyResult::Unmatched {
                return result;
            }
        }
        ApplyResult::Unmatched
    });
    if hit > 0 {
        for i in changed {
            rows[i].0 = serde_json::to_vec(&rows[i].1).map_err(|e| e.to_string())?;
        }
        let mut body = Vec::new();
        for (raw, _) in rows {
            body.extend_from_slice(&raw);
            body.push(b'\n');
        }
        crate::store::write_atomic(path, &body)?;
    }
    retain_unmatched(pending, keep);
    Ok(hit)
}

pub(super) fn apply_settlements_in(
    inbox: &Path,
    path: &PathBuf,
    retry: &mut Retry,
    accounts: impl FnOnce() -> Vec<Account>,
    path_for: impl Fn(u32) -> Result<PathBuf, String>,
) -> u32 {
    let now = now_secs();
    let idle = retry.idle(path, now);
    if idle && (retry.blocked || !has_settlements(inbox)) {
        return 0;
    }
    // 대기 파일을 읽지 못하면 새 보고는 수신함에 남겨 둔다.
    let Ok(mut store) = PendingStore::load_or_quarantine(path, now) else {
        retry.block_load(path, now);
        return 0;
    };
    let (incoming, claimed) = claim_settlements(inbox);
    if idle && claimed.is_empty() {
        return 0;
    }
    retry.begin(path, now);
    if claimed.is_empty() && store.entries.is_empty() {
        retry.watch(path.clone());
        return 0;
    }
    let previous_len = store.entries.len();
    store.merge(incoming, now);
    let pending = &mut store.entries;
    let _guard = history_guard();
    let accounts = accounts();
    let root = accounts
        .iter()
        .find(|a| a.index == 0)
        .map(|a| a.address.as_str())
        .unwrap_or("");
    let mut applied = 0;
    let mut archives = Vec::new();
    for account in &accounts {
        if pending.is_empty() {
            break;
        }
        let Ok(hot) = path_for(account.index) else {
            continue;
        };
        let scope = Scope {
            root,
            address: &account.address,
        };
        let archive = history_archive_path(&hot);
        archives.push((archive, scope));
        if let HistoryRead::Loaded(mut list) = read_history_checked(&hot) {
            let (hit, keep) = apply_reports(pending, |s| apply_settlement(&mut list, s, scope));
            if hit == 0 || write_json(hot.clone(), &list).is_ok() {
                retain_unmatched(pending, keep);
                applied += hit;
            }
        }
        retry.watch(hot);
    }
    for (archive, scope) in archives {
        if pending.is_empty() {
            break;
        }
        if let Ok(hit) = settle_in_archive(&archive, pending, scope) {
            applied += hit;
        }
        retry.watch(archive);
    }
    drop(_guard);
    // 교체 후 디렉터리 동기화까지 성공해야 원본 묶음을 지울 수 있다.
    let unchanged = claimed.is_empty()
        && previous_len == pending.len()
        && previous_len <= super::pending::PENDING_MAX_ENTRIES;
    if unchanged || store.save(path).is_ok() {
        for file in claimed {
            let _ = fs::remove_file(file);
        }
    } else {
        retry.blocked = true;
    }
    retry.watch(path.clone());
    applied
}

#[tauri::command]
pub(crate) fn apply_x402_settlements(app: tauri::AppHandle) -> u32 {
    use tauri::Emitter;
    let applied = apply_inbox();
    if applied > 0 {
        let _ = app.emit("history-changed", applied);
    }
    applied
}

pub(crate) fn apply_inbox() -> u32 {
    static RETRY: std::sync::LazyLock<std::sync::Mutex<Retry>> =
        std::sync::LazyLock::new(Default::default);
    let Ok(dir) = jigap_dir() else { return 0 };
    let chain = active_chain().chain_id;
    let file = |stem| chain_file_name(chain, stem);
    let mut retry = RETRY.lock().unwrap_or_else(|e| e.into_inner());
    apply_settlements_in(
        &dir.join(file("x402_settlements")),
        &dir.join(file("x402_pending")),
        &mut retry,
        || {
            let Ok(wallet) = crate::wallet::read_encrypted() else {
                return vec![];
            };
            let mut accounts = wallet.accounts();
            let active = wallet.active_account().index;
            accounts.sort_by_key(|a| a.index != active);
            accounts
        },
        |i| Ok(dir.join(account_file_name(&file("history"), i))),
    )
}
