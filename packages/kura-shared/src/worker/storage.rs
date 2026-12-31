// 워커 규칙·실행 기록 파일 입출력. 심볼릭 링크와 일반 파일이 아닌 경로는 읽지도 쓰지도 않는다.
// 규칙 파일 손상은 실행을 멈추는 오류로 돌려주고, 실행 기록 손상은 격리한 뒤 새로 시작한다.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    evaluate_change_and_notify, sanitize_run_text, validate_worker_rules_file, NotifyPolicy,
    WorkerRulesFile, WorkerRunRecord, WorkerRunsFile, MAX_ERROR_CHARS, MAX_RULE_NAME_CHARS,
    MAX_SUMMARY_CHARS, WORKER_RULES_FILE, WORKER_RULES_MAX_BYTES, WORKER_RUNS_FILE,
    WORKER_RUNS_MAX_BYTES, WORKER_RUNS_MAX_ENTRIES, WORKER_RUNS_VERSION,
};

/// 실행 기록 덧붙이기를 직렬화하는 잠금 파일. 모든 참여자가 같은 inode를 잠그도록 지우지 않는다.
pub const WORKER_RUNS_LOCK_FILE: &str = "worker_runs.lock";
const MAX_LAST_FINISHED_KEYS: usize = 64;

// 크레이트 의존을 늘리지 않으려고 OS·아키텍처별 상수를 직접 둔다.
#[cfg(target_vendor = "apple")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(target_vendor = "apple")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(all(unix, not(target_vendor = "apple"), any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW: i32 = 0o100000;
#[cfg(all(unix, not(target_vendor = "apple"), not(any(target_arch = "aarch64", target_arch = "arm"))))]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(all(unix, not(target_vendor = "apple")))]
const O_NONBLOCK: i32 = 0o4000;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn worker_rules_path(dir: &Path) -> PathBuf {
    dir.join(WORKER_RULES_FILE)
}

pub fn worker_runs_path(dir: &Path) -> PathBuf {
    dir.join(WORKER_RUNS_FILE)
}

fn not_regular() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "not a regular file")
}

/// 기존 경로가 존재하면 일반 파일일 때만 허용한다(심볼릭 링크·특수 파일·디렉터리 거부).
fn reject_non_regular_existing(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(not_regular()),
        Err(e) => Err(e),
    }
}

/// 링크를 따라가지 않고 연다. FIFO 등에서 멈추지 않도록 Unix는 비차단으로 연다.
fn open_nofollow(path: &Path, opts: &mut OpenOptions) -> io::Result<File> {
    reject_non_regular_existing(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW | O_NONBLOCK);
    }
    let file = opts.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

enum ReadFail {
    /// 링크·특수 파일·입출력 오류. 격리하지 않고 그대로 실패한다.
    Unsafe(String),
    /// 크기 초과·형식 오류. 실행 기록은 격리 후 새로 시작할 수 있다.
    Corrupt(String),
}

impl ReadFail {
    fn message(self) -> String {
        match self {
            Self::Unsafe(m) | Self::Corrupt(m) => m,
        }
    }
}

fn read_capped(path: &Path, max: usize) -> Result<Option<Vec<u8>>, ReadFail> {
    let file = match open_nofollow(path, OpenOptions::new().read(true)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ReadFail::Unsafe(format!("{}: {e}", path.display()))),
    };
    let mut buf = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ReadFail::Unsafe(e.to_string()))?;
    if buf.len() > max {
        return Err(ReadFail::Corrupt(format!(
            "{} exceeds {max} bytes",
            path.display()
        )));
    }
    Ok(Some(buf))
}

/// 규칙 파일을 읽는다. 없으면 빈 기본값, 손상·초과·미지 필드·검증 실패는 모두 오류다.
pub fn read_worker_rules_in(dir: &Path) -> Result<WorkerRulesFile, String> {
    let Some(buf) =
        read_capped(&worker_rules_path(dir), WORKER_RULES_MAX_BYTES).map_err(ReadFail::message)?
    else {
        return Ok(WorkerRulesFile::default());
    };
    let parsed: WorkerRulesFile = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
    validate_worker_rules_file(parsed)
}

fn parse_runs(path: &Path) -> Result<WorkerRunsFile, ReadFail> {
    let Some(buf) = read_capped(path, WORKER_RUNS_MAX_BYTES)? else {
        return Ok(WorkerRunsFile::default());
    };
    let parsed: WorkerRunsFile =
        serde_json::from_slice(&buf).map_err(|e| ReadFail::Corrupt(e.to_string()))?;
    if parsed.v != WORKER_RUNS_VERSION {
        return Err(ReadFail::Corrupt(format!(
            "Unsupported worker runs version: {}",
            parsed.v
        )));
    }
    Ok(parsed)
}

/// 실행 기록을 읽는다(인덱스 0이 가장 최근). 없으면 빈 목록이다.
pub fn read_worker_runs_in(dir: &Path) -> Result<WorkerRunsFile, String> {
    parse_runs(&worker_runs_path(dir)).map_err(ReadFail::message)
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    if fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 0600 임시 파일에 쓰고 동기화한 뒤 원자적으로 교체한다.
fn write_atomic(dir: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    ensure_dir(dir)?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{name}.{}.{}.{seq}.tmp",
        std::process::id(),
        now_nanos()
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = open_nofollow(&tmp, &mut opts).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    match written.and_then(|()| crate::rename_atomic(&tmp, target)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// 검증을 통과한 규칙 파일만 원자적으로 쓴다. 기존 대상이 링크·특수 파일이면 덮어쓰지 않는다.
pub fn write_worker_rules_in(dir: &Path, file: &WorkerRulesFile) -> Result<(), String> {
    let clean = validate_worker_rules_file(file.clone())?;
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    if bytes.len() > WORKER_RULES_MAX_BYTES {
        return Err(format!(
            "worker rules exceed {WORKER_RULES_MAX_BYTES} bytes"
        ));
    }
    let target = worker_rules_path(dir);
    reject_non_regular_existing(&target).map_err(|e| e.to_string())?;
    write_atomic(dir, &target, &bytes).map_err(|e| e.to_string())
}

/// 링크와 특수 파일을 거부하며 0600 잠금 파일을 연다(실행 기록·워커 데몬 공용).
pub fn open_lock_nofollow(dir: &Path, file_name: &str) -> io::Result<File> {
    ensure_dir(dir)?;
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    open_nofollow(&dir.join(file_name), &mut opts)
}

fn open_lock(dir: &Path) -> io::Result<File> {
    open_lock_nofollow(dir, WORKER_RUNS_LOCK_FILE)
}

struct LockGuard(File);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn clean_opt(v: Option<String>, max_chars: usize) -> Option<String> {
    v.map(|s| sanitize_run_text(&s, max_chars))
        .filter(|s| !s.is_empty())
}

fn clean_record(mut r: WorkerRunRecord) -> WorkerRunRecord {
    r.run_id = sanitize_run_text(&r.run_id, 64);
    r.rule_id = sanitize_run_text(&r.rule_id, 48);
    r.rule_name = sanitize_run_text(&r.rule_name, MAX_RULE_NAME_CHARS);
    r.paid_usdc = clean_opt(r.paid_usdc, 32);
    r.quoted_usdc = clean_opt(r.quoted_usdc, 32);
    r.settlement_tx = clean_opt(r.settlement_tx, 80);
    r.body_sha256 = clean_opt(r.body_sha256, 80);
    r.summary = sanitize_run_text(&r.summary, MAX_SUMMARY_CHARS);
    r.detail = sanitize_run_text(&r.detail, MAX_ERROR_CHARS);
    r
}

fn record_last_finished(file: &mut WorkerRunsFile, rule_id: &str, finished_at: u64) {
    if rule_id.is_empty() {
        return;
    }
    let slot = file
        .last_finished
        .entry(rule_id.to_string())
        .or_insert(finished_at);
    *slot = (*slot).max(finished_at);
    // 삭제된 규칙 흔적이 무한히 쌓이지 않도록 오래된 항목부터 정리한다.
    while file.last_finished.len() > MAX_LAST_FINISHED_KEYS {
        let oldest = file
            .last_finished
            .iter()
            .min_by_key(|(_, &ts)| ts)
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                file.last_finished.remove(&k);
            }
            None => break,
        }
    }
}

/// 잠금 안에서 실행 기록을 맨 앞에 덧붙이고 최신 100건만 남긴다.
/// `notify`를 주면 같은 잠금 안에서 직전 기록을 대조해 `changed`·`should_notify`를 원자적으로 확정한다.
/// 손상된 기록은 `worker_runs.json.broken.<ts>.<pid>`로 옮긴 뒤 새로 시작하고, 링크는 오류로 멈춘다.
pub fn append_worker_run_with_notify_in(
    dir: &Path,
    notify: Option<NotifyPolicy>,
    mut record: WorkerRunRecord,
) -> Result<WorkerRunsFile, String> {
    let lock = open_lock(dir).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let _guard = LockGuard(lock);
    let path = worker_runs_path(dir);
    let mut file = match parse_runs(&path) {
        Ok(f) => f,
        Err(ReadFail::Unsafe(m)) => return Err(m),
        Err(ReadFail::Corrupt(_)) => {
            let ts = now_nanos() / 1_000_000_000;
            let broken = dir.join(format!(
                "{WORKER_RUNS_FILE}.broken.{ts}.{}",
                std::process::id()
            ));
            crate::rename_atomic(&path, &broken).map_err(|e| e.to_string())?;
            WorkerRunsFile::default()
        }
    };
    if let Some(policy) = notify {
        let (prev_status, prev_ok) = file.previous_for(&record.rule_id);
        let (changed, should_notify) = evaluate_change_and_notify(
            policy,
            record.status,
            record.body_sha256.as_deref(),
            prev_ok,
            prev_status,
        );
        record.changed = changed;
        record.should_notify = should_notify;
    }
    let clean = clean_record(record);
    record_last_finished(&mut file, &clean.rule_id, clean.finished_at);
    file.runs.insert(0, clean);
    file.runs.truncate(WORKER_RUNS_MAX_ENTRIES);
    let mut bytes = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
    while bytes.len() > WORKER_RUNS_MAX_BYTES && file.runs.len() > 1 {
        file.runs.pop();
        bytes = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
    }
    if bytes.len() > WORKER_RUNS_MAX_BYTES {
        return Err(format!("worker runs exceed {WORKER_RUNS_MAX_BYTES} bytes"));
    }
    write_atomic(dir, &path, &bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

/// 잠금 안에서 실행 기록을 맨 앞에 덧붙이고 최신 100건만 남긴다.
pub fn append_worker_run_in(dir: &Path, record: WorkerRunRecord) -> Result<WorkerRunsFile, String> {
    append_worker_run_with_notify_in(dir, None, record)
}
