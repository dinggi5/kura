use alloy::primitives::keccak256;
use kura_shared::{
    normalize_evm_address, prune_taint_store, taint_store_paths, ResponseTaint, TaintStoreFile,
    TAINT_DIR_NAME, TAINT_MAX_ITEMS_PER_ENTRY, TAINT_MAX_SCAN_BYTES, TAINT_MAX_STR_CHARS,
    TAINT_STORE_VERSION, TAINT_UNATTRIBUTED_KEY,
};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

static FAILURES: LazyLock<Mutex<HashMap<PathBuf, u64>>> = LazyLock::new(Default::default);

pub(super) fn key(owner: Option<&str>) -> String {
    owner
        .and_then(|a| normalize_evm_address(a).ok())
        .map(|s| alloy::hex::encode(keccak256(s.as_bytes())))
        .unwrap_or_else(|| TAINT_UNATTRIBUTED_KEY.to_owned())
}

fn private_dir(dir: &Path) -> io::Result<()> {
    let mut opts = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        opts.mode(0o700);
    }
    opts.recursive(true).create(dir)?;
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o777 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn private_file(path: &Path, new: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).create_new(new);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    if !new && path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let f = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let m = f.metadata()?;
        if m.nlink() != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if m.mode() & 0o777 != 0o600 {
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(f)
}

fn exclusive(path: &Path) -> io::Result<File> {
    let f = private_file(path, false)?;
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if start.elapsed() >= Duration::from_millis(500) => {
                return Err(io::ErrorKind::TimedOut.into())
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn replace(path: &Path, store: &TaintStoreFile) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", crate::payment::new_id()));
    let saved = (|| {
        let bytes = serde_json::to_vec(store)?;
        if bytes.len() > TAINT_MAX_SCAN_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        {
            let mut file = private_file(&tmp, true)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        kura_shared::rename_atomic(&tmp, path)
    })();
    if saved.is_err() {
        let _ = fs::remove_file(tmp);
    }
    saved
}

fn valid_origin(s: &str) -> bool {
    s.len() <= TAINT_MAX_STR_CHARS
        && reqwest::Url::parse(s)
            .ok()
            .as_ref()
            .and_then(super::extract::origin)
            .as_deref()
            == Some(s)
}

fn read(path: &Path) -> io::Result<TaintStoreFile> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > TAINT_MAX_SCAN_BYTES as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let store: TaintStoreFile = serde_json::from_slice(&fs::read(path)?)?;
    if store.v != TAINT_STORE_VERSION
        || store.entries.iter().any(|e| {
            !valid_origin(&e.source_origin)
                || e.cross_origins.len() > TAINT_MAX_ITEMS_PER_ENTRY
                || e.addresses.len() > TAINT_MAX_ITEMS_PER_ENTRY
                || e.cross_origins.iter().any(|s| !valid_origin(s))
                || e.addresses
                    .iter()
                    .any(|s| normalize_evm_address(s).as_ref() != Ok(s))
        })
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(store)
}

// 잠금 파일은 교체하지 않는다. 빈 파일은 최초 사용, 0은 초기화 완료, 양수는 미복구 장애 시각이다.
fn mark(lock: &mut File, at: u64) -> io::Result<()> {
    lock.rewind()?;
    lock.write_all(&at.to_le_bytes())?;
    lock.set_len(8)?;
    lock.sync_all()
}

pub(super) fn update(
    dir: &Path,
    key: &str,
    entries: Vec<ResponseTaint>,
    now: u64,
) -> io::Result<TaintStoreFile> {
    let (path, lock_path) = taint_store_paths(dir, key).ok_or(io::ErrorKind::InvalidInput)?;
    let result = (|| {
        private_dir(&dir.join(TAINT_DIR_NAME))?;
        let mut lock = exclusive(&lock_path)?;
        let len = lock.metadata()?.len();
        let mut bytes = [0; 8];
        let marker = match len {
            0 => 0,
            8 => {
                lock.read_exact(&mut bytes)?;
                u64::from_le_bytes(bytes)
            }
            _ => now,
        };
        let mut store = match read(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound && len == 0 => TaintStoreFile::default(),
            Err(_) => TaintStoreFile {
                store_degraded_at: Some(now),
                ..Default::default()
            },
        };
        let memory = FAILURES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&path);
        let degraded = marker.max(memory.unwrap_or(0));
        if degraded > 0 {
            store.store_degraded_at = Some(degraded.max(store.store_degraded_at.unwrap_or(0)));
        }
        // 같은 초의 기록은 새 항목이 앞에 오도록 병합한다.
        let writing = !entries.is_empty();
        store.entries.splice(..0, entries.into_iter().rev());
        prune_taint_store(&mut store, now);
        if let Err(err) = replace(&path, &store) {
            store.store_degraded_at = Some(now);
            mark(&mut lock, now)?;
            if writing {
                return Err(err);
            }
        } else if len != 8 || marker != 0 {
            mark(&mut lock, 0)?;
        }
        Ok(store)
    })();
    if result.is_err() {
        FAILURES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path, now);
    }
    result
}
