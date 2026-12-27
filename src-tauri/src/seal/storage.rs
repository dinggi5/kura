use super::{
    diff::SealState,
    invalid,
    model::{json_hash, SealV1},
};
use crate::{
    policy::WalletOwner,
    store::{data_dir, write_atomic_durable, DurableError},
};
use alloy::primitives::{keccak256, B256};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};

static WRITER: Mutex<()> = Mutex::new(());
pub(super) type SealWriteGuard = MutexGuard<'static, ()>;
pub(super) fn guard() -> SealWriteGuard {
    WRITER.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) enum FileData {
    Missing,
    Unreadable,
    Oversize(B256),
    Bytes(Vec<u8>),
}

impl FileData {
    pub fn bytes(&self) -> Result<&[u8], String> {
        match self {
            Self::Bytes(b) => Ok(b),
            _ => Err(invalid()),
        }
    }

    pub fn evidence(&self) -> (u8, Option<B256>) {
        match self {
            Self::Missing => (0, None),
            Self::Unreadable => (1, None),
            Self::Oversize(digest) => (2, Some(*digest)),
            Self::Bytes(b) => (3, Some(keccak256(b))),
        }
    }
}

pub(super) fn read(path: &Path, max: usize) -> FileData {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return FileData::Missing,
        _ => return FileData::Unreadable,
    };
    let mut buf = Vec::new();
    match fs::File::open(path).and_then(|f| f.take(max as u64 + 1).read_to_end(&mut buf)) {
        Err(_) => FileData::Unreadable,
        Ok(n) if n > max => FileData::Oversize(json_hash((
            meta.len(),
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()),
            keccak256(&buf),
        ))),
        Ok(_) => FileData::Bytes(buf),
    }
}

pub(crate) fn durable(result: Result<(), DurableError>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(DurableError::NotWritten(e)) => Err(e),
        Err(DurableError::NotDurable(e)) => {
            // 재동기화는 시도하되, 실패가 발생한 작업을 성공으로 보고하지 않는다.
            let _ = fs::File::open(data_dir()?).and_then(|f| f.sync_all());
            Err(e)
        }
    }
}

pub(super) fn write(path: &PathBuf, data: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(data).map_err(|_| invalid())?;
    durable(write_atomic_durable(path, &bytes))
}

pub(super) fn save(seal: &SealV1) -> Result<(), String> {
    let data = seal.encode()?;
    durable(write_atomic_durable(&data_dir()?.join("seal.json"), &data))
}

#[derive(Default)]
struct SeenSeal {
    seq: u64,
    digest: B256,
    blocked: Option<SealState>,
    authenticated: Option<[u8; 32]>,
}

type Instance = (PathBuf, WalletOwner, [u8; 16]);
static SEEN: LazyLock<Mutex<HashMap<Instance, SeenSeal>>> = LazyLock::new(Default::default);

fn with_seen<T>(
    owner: &WalletOwner,
    id: [u8; 16],
    f: impl FnOnce(&mut SeenSeal) -> T,
) -> Result<T, String> {
    let key = (data_dir()?, owner.clone(), id);
    let mut all = SEEN.lock().map_err(|_| invalid())?;
    Ok(f(all.entry(key).or_default()))
}

pub(super) fn observe(record: &SealV1) -> Result<bool, String> {
    let digest = json_hash(record);
    with_seen(&record.owner, record.wallet_id.0, |s| {
        if record.seq < s.seq || (s.seq == record.seq && s.digest != digest) {
            return false;
        }
        s.seq = record.seq;
        s.digest = digest;
        true
    })
}

pub(super) fn is_rollback_readonly(record: &SealV1) -> Result<bool, String> {
    let digest = json_hash(record);
    let key = (data_dir()?, record.owner.clone(), record.wallet_id.0);
    let all = SEEN.lock().map_err(|_| invalid())?;
    Ok(all
        .get(&key)
        .is_some_and(|s| record.seq < s.seq || (s.seq == record.seq && s.digest != digest)))
}

pub(super) fn has_other_authenticated_wallet(
    current: Option<(&WalletOwner, [u8; 16])>,
) -> Result<bool, String> {
    let dir = data_dir()?;
    let all = SEEN.lock().map_err(|_| invalid())?;
    Ok(all.iter().any(|((path, owner, id), seen)| {
        *path == dir && current != Some((owner, *id)) && seen.authenticated.is_some()
    }))
}

pub(super) fn status(
    owner: &WalletOwner,
    id: [u8; 16],
    fingerprint: [u8; 32],
) -> Result<SealState, String> {
    with_seen(owner, id, |s| {
        s.blocked.unwrap_or(match s.authenticated {
            None => SealState::Unverified,
            Some(f) if f == fingerprint => SealState::Ok,
            Some(_) => SealState::Invalid,
        })
    })
}

pub(super) fn block(owner: &WalletOwner, id: [u8; 16], state: SealState) {
    let first = with_seen(owner, id, |s| {
        let first = s.blocked.is_none();
        if first || state == SealState::WriteFailed {
            s.blocked = Some(state);
        }
        first
    })
    .unwrap_or(true);
    if first {
        super::gate::notify(true);
    }
}

pub(super) fn authenticate(
    record: &SealV1,
    fingerprint: [u8; 32],
    recover: bool,
    root: &alloy::signers::local::PrivateKeySigner,
) -> Result<(), String> {
    if !observe(record)? {
        return Err(invalid());
    }
    with_seen(&record.owner, record.wallet_id.0, |s| {
        if recover {
            s.blocked = None;
        }
        if s.blocked.is_some() {
            return Err(invalid());
        }
        s.authenticated = Some(fingerprint);
        Ok(())
    })??;
    super::anchor::advance(record, root);
    Ok(())
}

// 잘못된 헤더나 지갑 교체로 (owner, id)를 읽을 수 없어도 이전 인스턴스의 차단을 유지한다.
pub(super) fn invalidate_other_wallets(
    current: Option<(&WalletOwner, [u8; 16])>,
) -> Result<(), String> {
    let dir = data_dir()?;
    let mut changed = false;
    {
        let mut all = SEEN.lock().map_err(|_| invalid())?;
        for ((path, owner, id), seen) in all.iter_mut() {
            if *path == dir
                && current != Some((owner, *id))
                && seen.authenticated.is_some()
                && seen.blocked.is_none()
            {
                seen.blocked = Some(SealState::Invalid);
                changed = true;
            }
        }
    }
    if changed {
        super::gate::notify(true);
    }
    Ok(())
}

/// 테스트에서 앱 재시작을 흉내 낸다: 현재 폴더의 실행 중 순번 감시를 비운다.
#[cfg(test)]
pub(super) fn forget_runtime() {
    if let Ok(dir) = data_dir() {
        forget_runtime_dir(&dir);
    }
}

/// 테스트 폴더 정리 시 해당 폴더의 실행 중 순번 감시만 제거한다.
#[cfg(test)]
pub(super) fn forget_runtime_dir(dir: &Path) {
    SEEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(path, _, _), _| path != dir);
}
