use super::{new_record_id, now_secs};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) const PENDING_TTL_SECS: u64 = 7 * 86_400;
pub(super) const PENDING_MAX_ENTRIES: usize = 1_024;
const RETRY_IDLE_SECS: u64 = 60;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub(super) struct PendingSettlement {
    pub nonce: String,
    pub tx: String,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorizer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_owner: Option<String>,
    #[serde(default)]
    pub first_seen: u64,
    /// 에이전트 키로 서명된 조달 영수증(정산 성공 보고에만 실린다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<crate::policy::SignedNote>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct PendingStore {
    v: u8,
    pub entries: Vec<PendingSettlement>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PendingLoadError {
    CorruptJson,
    UnsupportedVersion,
    Io,
}

impl PendingStore {
    fn empty() -> Self {
        Self {
            v: 1,
            entries: Vec::new(),
        }
    }

    pub fn load(path: &Path) -> Result<Self, PendingLoadError> {
        use PendingLoadError::*;
        let raw = match fs::read(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::empty()),
            Err(_) => return Err(Io),
        };
        // 새 버전은 항목 형식도 바뀔 수 있으므로 버전을 먼저 확인한다.
        let json: serde_json::Value = serde_json::from_slice(&raw).map_err(|_| CorruptJson)?;
        if json.get("v").ok_or(CorruptJson)? != 1 {
            return Err(UnsupportedVersion);
        }
        serde_json::from_value(json).map_err(|_| CorruptJson)
    }

    pub fn load_or_quarantine(path: &Path, now: u64) -> Result<Self, PendingLoadError> {
        use PendingLoadError::*;
        match Self::load(path) {
            Err(CorruptJson) => {
                let mut aside = path.with_extension(format!("broken.{now}.json"));
                // 같은 초에 격리한 파일을 덮어쓰지 않는다.
                loop {
                    match fs::hard_link(path, &aside) {
                        Ok(()) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            aside = path
                                .with_extension(format!("broken.{now}.{}.json", new_record_id()));
                        }
                        Err(_) => return Err(Io),
                    }
                }
                fs::remove_file(path).map_err(|_| Io)?;
                eprintln!("[history] 손상된 정산 대기 파일 격리: {}", aside.display());
                Ok(Self::empty())
            }
            result => result,
        }
    }

    pub fn merge(&mut self, incoming: Vec<PendingSettlement>, now: u64) {
        self.entries.extend(incoming);
        self.entries
            .sort_by_cached_key(|s| (s.first_seen, s.nonce.to_ascii_lowercase()));
        // 만료 검사 전에 최초 기록을 선택해야 같은 보고로 보관 기간이 늘어나지 않는다.
        let mut seen = HashSet::new();
        self.entries.retain(|s| {
            seen.insert((
                s.nonce.to_ascii_lowercase(),
                s.success,
                s.tx.to_ascii_lowercase(),
                s.authorizer.as_deref().map(str::to_ascii_lowercase),
                s.root_owner.as_deref().map(str::to_ascii_lowercase),
            )) && now.saturating_sub(s.first_seen) <= PENDING_TTL_SECS
        });
    }

    pub fn save(&mut self, path: &PathBuf) -> Result<(), ()> {
        // 바로 반영할 수 있는 정산까지 상한 때문에 버리지 않도록 매칭 후에 자른다.
        let excess = self.entries.len().saturating_sub(PENDING_MAX_ENTRIES);
        self.entries.drain(..excess);
        let body = serde_json::to_vec(self).map_err(|_| ())?;
        crate::store::write_atomic_durable(path, &body).map_err(|_| ())?;
        if self.entries.is_empty() {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}

fn claim_inbox(path: &Path, prefix: &str) -> std::io::Result<()> {
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    let target = path.with_file_name(format!("{prefix}{}.{}", now_secs(), new_record_id()));
    // MCP가 읽은 묶음을 다시 쓰기 전에 가져가면 다음 수신 때 중복된다.
    lock.try_lock()?;
    fs::rename(path, target)
}

fn claimed_prefix(path: &Path) -> String {
    format!(
        ".{}.claimed.",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

pub(super) fn has_settlements(path: &Path) -> bool {
    if path.exists() {
        return true;
    }
    let Some(files) = path.parent().and_then(|dir| fs::read_dir(dir).ok()) else {
        return false;
    };
    let prefix = claimed_prefix(path);
    files
        .flatten()
        .any(|file| file.file_name().to_string_lossy().starts_with(&prefix))
}

pub(super) fn claim_settlements(path: &Path) -> (Vec<PendingSettlement>, Vec<PathBuf>) {
    let mut entries = Vec::new();
    let mut consumed = Vec::new();
    let Some(dir) = path.parent() else {
        return (entries, consumed);
    };
    let prefix = claimed_prefix(path);
    if path.exists() {
        let _ = claim_inbox(path, &prefix);
    }
    let mut files = Vec::new();
    for file in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        let first_seen = suffix
            .split('.')
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| modified_secs(&file))
            .min(now_secs());
        files.push((first_seen, file.path()));
    }
    files.sort();
    for (first_seen, path) in files {
        let Ok(raw) = fs::read(&path) else { continue };
        let Ok(batch) = serde_json::from_slice::<Vec<PendingSettlement>>(&raw) else {
            continue;
        };
        for mut report in batch {
            // 재시작 후에도 처음 분리한 시각을 기준으로 만료시킨다.
            report.first_seen = first_seen;
            entries.push(report);
        }
        consumed.push(path);
    }
    (entries, consumed)
}

fn modified_secs(file: &fs::DirEntry) -> u64 {
    file.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or_else(now_secs, |d| d.as_secs())
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

#[derive(Default)]
pub(super) struct Retry {
    last: Option<(PathBuf, u64)>,
    watched: Vec<(PathBuf, Stamp)>,
    pub blocked: bool,
}

impl Retry {
    pub fn idle(&self, path: &Path, now: u64) -> bool {
        self.last.as_ref().is_some_and(|(last, at)| {
            last == path
                && now >= *at
                && now - at < RETRY_IDLE_SECS
                && self.watched.iter().all(|(p, old)| stamp(p) == *old)
        })
    }

    pub fn watch(&mut self, path: PathBuf) {
        let value = stamp(&path);
        self.watched.push((path, value));
    }

    pub fn begin(&mut self, path: &Path, now: u64) {
        self.blocked = false;
        self.last = Some((path.to_owned(), now));
        self.watched.clear();
        // 계정 추가와 시드 교체는 모두 지갑 파일을 교체한다.
        self.watch(path.with_file_name("wallet.enc"));
    }

    pub fn block_load(&mut self, path: &Path, now: u64) {
        self.blocked = true;
        self.last = Some((path.to_owned(), now));
        self.watched.clear();
        self.watch(path.to_owned());
    }
}
