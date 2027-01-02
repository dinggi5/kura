// 워커 규칙 저장소 — 앱만 쓰고, 마지막으로 쓴 다이제스트를 무결성 기준점에 고정한다.
// 기준점과 어긋나거나 기준점 없이 나타난 파일은 외부 주입으로 보고 어떤 규칙도 실행하지 않는다.

use super::rules::{check_service, merge};
use super::WorkerRuleInput;
use crate::i18n::{tf, ts};
use crate::integrity::{self, Check, WriteErr};
use crate::policy::worker::{
    clear_worker_unsettled_in, open_lock_nofollow, read_worker_runs_in,
    recover_interrupted_runs_in, rule_id_ok, validate_worker_rules_file, worker_rules_path,
    WorkerRule, WorkerRulesFile, WorkerRunRecord, WorkerRunStart, WorkerRunTrigger,
    WorkerRunsFile, WORKER_DAEMON_LOCK_FILE, WORKER_RULES_FILE, WORKER_RULES_MAX_BYTES,
    WORKER_RUNS_MAX_ENTRIES,
};
use crate::store::{data_dir, now_secs, write_atomic_durable, DurableError};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// 규칙 파일 읽기·쓰기를 직렬화한다. 보유 중에는 키 발급·회수·봉인 잠금을 잡지 않는다.
static WORKER_RULES_LOCK: Mutex<()> = Mutex::new(());

/// 규칙 파일을 기준점과 대조한 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RulesIntegrity {
    /// 파일도 기준점도 없다(규칙을 만든 적 없음).
    Fresh,
    Verified(WorkerRulesFile),
    /// 변조·삭제·외부 주입·형식 오류.
    Tampered,
    /// 기준점 저장소를 확인하지 못했다.
    StoreUnavailable(String),
}

fn rules_lock() -> MutexGuard<'static, ()> {
    WORKER_RULES_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn rules_path() -> Result<PathBuf, String> {
    Ok(worker_rules_path(&data_dir()?))
}

pub(super) fn tampered() -> String {
    ts!(
        "자동화 규칙 파일이 앱 밖에서 바뀌어 모든 자동 실행을 멈췄습니다 — 규칙을 초기화해 주십시오.",
        "The automation rules file was changed outside the app, so all automatic runs are stopped — reset the rules."
    )
    .into()
}

fn not_regular() -> String {
    ts!(
        "자동화 규칙 파일 자리에 일반 파일이 아닌 항목이 있어 건드리지 않았습니다.",
        "Something other than a regular file sits where the automation rules file should be, so it was left alone."
    )
    .into()
}

enum Raw {
    Absent,
    Bytes(Vec<u8>),
    Tampered,
    Io(String),
}

/// 링크·특수 파일·크기 초과는 변조로 본다. FIFO에서 멈추지 않도록 Unix는 비차단으로 연다.
fn read_raw(path: &Path) -> Raw {
    match fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => return Raw::Tampered,
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Raw::Absent,
        Err(e) => return Raw::Io(e.to_string()),
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Raw::Absent,
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Raw::Tampered,
        Err(e) => return Raw::Io(e.to_string()),
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Raw::Tampered;
    }
    let mut buf = Vec::new();
    if let Err(e) = file
        .take(WORKER_RULES_MAX_BYTES as u64 + 1)
        .read_to_end(&mut buf)
    {
        return Raw::Io(e.to_string());
    }
    if buf.len() > WORKER_RULES_MAX_BYTES {
        return Raw::Tampered;
    }
    Raw::Bytes(buf)
}

fn classify(path: &Path) -> RulesIntegrity {
    let raw = match read_raw(path) {
        Raw::Absent => None,
        Raw::Bytes(b) => Some(b),
        Raw::Tampered => return RulesIntegrity::Tampered,
        Raw::Io(e) => return RulesIntegrity::StoreUnavailable(e),
    };
    match integrity::check(path, raw.as_deref()) {
        Err(e) => RulesIntegrity::StoreUnavailable(e),
        Ok(Check::Fresh) => RulesIntegrity::Fresh,
        // 기준점 없이 나타난 파일은 앱이 쓴 적이 없으므로 주입으로 본다.
        Ok(Check::Broken | Check::Unanchored) => RulesIntegrity::Tampered,
        Ok(Check::Verified) => {
            let parsed = raw
                .as_deref()
                .and_then(|b| serde_json::from_slice::<WorkerRulesFile>(b).ok())
                .and_then(|f| validate_worker_rules_file(f).ok());
            parsed.map_or(RulesIntegrity::Tampered, RulesIntegrity::Verified)
        }
    }
}

/// 규칙 파일을 읽고 기준점과 대조한다.
pub(super) fn load_verified_rules() -> RulesIntegrity {
    let path = match rules_path() {
        Ok(p) => p,
        Err(e) => return RulesIntegrity::StoreUnavailable(e),
    };
    let _g = rules_lock();
    classify(&path)
}

/// 쓰기 전용: `(검증된 파일 또는 빈 기본값, 최초 생성 여부)`. 그 밖은 오류로 멈춘다.
fn writable(path: &Path) -> Result<(WorkerRulesFile, bool), String> {
    match classify(path) {
        RulesIntegrity::Fresh => Ok((WorkerRulesFile::default(), true)),
        RulesIntegrity::Verified(f) => Ok((f, false)),
        RulesIntegrity::Tampered => Err(tampered()),
        RulesIntegrity::StoreUnavailable(e) => Err(e),
    }
}

/// 수동 복구·재시작 시 보안 저장소 일시 오류 백오프 캐시를 비워 즉시 다시 확인한다.
pub(super) fn invalidate_integrity_backoff() {
    if let Ok(path) = rules_path() {
        integrity::invalidate_failed(&path);
    }
}

/// 검증 → 직렬화 → 기준점 고정 쓰기. `replace`는 신뢰할 수 없는 기존 파일 해시를 기준점에 남기지 않는다.
fn commit_rules(
    path: &Path,
    file: &WorkerRulesFile,
    touched: Option<&WorkerRule>,
    replace: bool,
) -> Result<WorkerRulesFile, String> {
    let clean = validate_worker_rules_file(file.clone())?;
    if let Some(rule) = touched {
        let dir = path.parent().ok_or_else(not_regular)?;
        check_service(dir, rule)?;
    }
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    if bytes.len() > WORKER_RULES_MAX_BYTES {
        return Err(tf!(
            "자동화 규칙이 최대 크기({} 바이트)를 넘어 저장하지 않았습니다.",
            "Automation rules exceed {} bytes, so nothing was saved.",
            WORKER_RULES_MAX_BYTES
        ));
    }
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(not_regular());
    }
    let target = path.to_path_buf();
    let write = || match write_atomic_durable(&target, &bytes) {
        Ok(()) => Ok(()),
        Err(DurableError::NotWritten(e)) => Err(WriteErr::NotWritten(e)),
        Err(DurableError::NotDurable(e)) => Err(WriteErr::Uncertain(e)),
    };
    if replace {
        integrity::commit_replace(path, &bytes, write, |e| e)?;
    } else {
        integrity::commit(path, &bytes, write, |e| e)?;
    }
    Ok(clean)
}

/// 규칙을 추가하거나 고친다. 돌려주는 값은 저장된 정규화 규칙이다.
pub(super) fn upsert_rule(input: &WorkerRuleInput, chain_id: u64) -> Result<WorkerRule, String> {
    let path = rules_path()?;
    let _g = rules_lock();
    let (current, fresh) = writable(&path)?;
    let (merged, rule) = merge(current, input, chain_id, now_secs())?;
    let saved = commit_rules(&path, &merged, Some(&rule), fresh)?;
    if let Some(dir) = path.parent() {
        let _ = clear_worker_unsettled_in(dir, Some(&rule.id));
    }
    saved
        .rules
        .into_iter()
        .find(|r| r.id == rule.id)
        .ok_or_else(tampered)
}

/// 규칙을 지운다. 마지막 규칙이어도 빈 파일을 남겨 기준점을 유지한다. `(지웠는지, 남은 개수)`.
pub(super) fn delete_rule(id: &str) -> Result<(bool, usize), String> {
    if !rule_id_ok(id) {
        return Err(tf!(
            "규칙 ID가 올바르지 않습니다: {id}",
            "Invalid rule ID: {id}"
        ));
    }
    let path = rules_path()?;
    let _g = rules_lock();
    let (mut file, fresh) = writable(&path)?;
    let before = file.rules.len();
    file.rules.retain(|r| r.id != id);
    if file.rules.len() == before {
        return Ok((false, before));
    }
    let saved = commit_rules(&path, &file, None, fresh)?;
    if let Some(dir) = path.parent() {
        let _ = clear_worker_unsettled_in(dir, Some(id));
    }
    Ok((true, saved.rules.len()))
}

/// 전체 일시정지를 바꾼다.
pub(super) fn set_paused(paused: bool) -> Result<bool, String> {
    let path = rules_path()?;
    let _g = rules_lock();
    let (mut file, fresh) = writable(&path)?;
    if file.paused == paused {
        return Ok(paused);
    }
    file.paused = paused;
    Ok(commit_rules(&path, &file, None, fresh)?.paused)
}

/// 변조된 파일을 옆으로 치우고 빈 규칙으로 기준점을 새로 잡는다.
pub(super) fn reset_rules() -> Result<(), String> {
    let path = rules_path()?;
    let dir = path.parent().ok_or_else(not_regular)?.to_path_buf();
    let _g = rules_lock();
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => {
            let aside = dir.join(format!("{WORKER_RULES_FILE}.broken.{}", now_secs()));
            crate::store::rename_atomic(&path, &aside).map_err(|e| e.to_string())?;
        }
        Ok(_) => return Err(not_regular()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    commit_rules(&path, &WorkerRulesFile::default(), None, true)?;
    let _ = clear_worker_unsettled_in(&dir, None);
    Ok(())
}

/// 실행 기록(최신순). 규칙 ID로 거르고 최대 100건까지 돌려준다.
pub(super) fn read_runs(
    rule_id: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<WorkerRunRecord>, String> {
    let dir = data_dir()?;
    let limit = limit.unwrap_or(20).clamp(1, WORKER_RUNS_MAX_ENTRIES);
    Ok(read_worker_runs_in(&dir)?
        .runs
        .into_iter()
        .filter(|r| rule_id.is_none_or(|id| r.rule_id == id))
        .take(limit)
        .collect())
}

/// 실행 기록 파일 전체(다음 예정·멈춘 규칙 판정용). 읽지 못하면 비어 있다.
pub(super) fn runs_file() -> WorkerRunsFile {
    data_dir()
        .and_then(|d| read_worker_runs_in(&d))
        .unwrap_or_default()
}

/// 중단된 프로세스가 서명을 보낸 뒤였으면 그 실행을 «결과 불명» 기록으로 남긴다.
/// `dead`는 이미 끝난 것이 확실한 실행만 골라야 한다.
pub(super) fn recover_interrupted(dead: impl Fn(&WorkerRunStart) -> bool) -> Vec<WorkerRunRecord> {
    let summary = ts!(
        "서명을 보낸 뒤 실행이 끊겼습니다. 결제됐을 수 있으니 지갑 내역을 확인하십시오.",
        "The run was cut off after the signature was sent. It may have been paid, so check wallet history."
    );
    data_dir()
        .and_then(|d| recover_interrupted_runs_in(&d, summary, dead))
        .unwrap_or_else(|e| {
            eprintln!("[kura] 끊긴 자동 실행을 확인하지 못했습니다: {e}");
            Vec::new()
        })
}

/// 데몬을 내린 뒤 끊긴 예약 실행을 되살린다. 터미널에서 띄운 다른 데몬이 살아 있으면 건드리지 않는다.
pub(super) fn recover_scheduled() -> Vec<WorkerRunRecord> {
    let Ok(lock) = data_dir()
        .and_then(|d| open_lock_nofollow(&d, WORKER_DAEMON_LOCK_FILE).map_err(|e| e.to_string()))
    else {
        return Vec::new();
    };
    if lock.try_lock().is_err() {
        return Vec::new();
    }
    let out = recover_interrupted(|s| s.trigger == WorkerRunTrigger::Scheduled);
    let _ = lock.unlock();
    out
}
