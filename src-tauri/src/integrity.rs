// 파일 무결성 기준점 — 마지막으로 쓴 파일 다이제스트를 앱 폴더 밖 보안 저장소에 둔다.
// 파일만 지우거나 예전 사본으로 되돌리거나 고치면 기준점과 어긋나 최초 실행과 구분된다.

use crate::i18n::ts;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const HEAD_V1: u8 = 1;
/// 키체인 접근에 실패하면 잠시 뒤 다시 묻는다. 상시 폴링이 확인 창을 반복 띄우지 않게 한다.
const RETRY: Duration = Duration::from_secs(30);

/// 읽은 파일을 기준점과 대조한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// 기준점도 파일도 없다(최초 실행).
    Fresh,
    /// 기준점 없이 파일만 있다(이전 판에서 올라옴). 다음 기록 때 기준점을 만든다.
    Unanchored,
    /// 파일이 기준점과 일치한다.
    Verified,
    /// 기준점은 있는데 파일이 없거나 다르다.
    Broken,
}

/// 디스크 쓰기 실패 구분 — 교체 전 실패는 기준점을 원복할 수 있고, 교체 여부가 불확실하면 넓힌 기준점을 유지한다.
pub(crate) enum WriteErr<E> {
    NotWritten(E),
    Uncertain(E),
}

#[derive(Clone)]
enum Cached {
    Absent,
    Present(Vec<[u8; 32]>),
    Failed(Instant),
}

static GEN: AtomicU64 = AtomicU64::new(0);
static CACHE: LazyLock<Mutex<HashMap<PathBuf, (u64, Cached)>>> = LazyLock::new(Default::default);

pub(crate) fn unavailable() -> String {
    ts!(
        "키체인에서 장부 기준점을 확인하지 못해 결제를 멈췄습니다.",
        "Payments are paused because the ledger checkpoint in Keychain couldn't be verified."
    )
    .into()
}

fn account(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    format!("file-head:{}", alloy::primitives::hex::encode(&digest[..16]))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn decode(raw: &[u8]) -> Option<Vec<[u8; 32]>> {
    let (&[v, n], rest) = raw.split_first_chunk::<2>()?;
    if v != HEAD_V1 || n == 0 || rest.len() != n as usize * 32 {
        return None;
    }
    Some(
        rest.chunks_exact(32)
            .map(|c| c.try_into().expect("32바이트 조각"))
            .collect(),
    )
}

fn encode(digests: &[[u8; 32]]) -> Vec<u8> {
    let mut out = vec![HEAD_V1, digests.len() as u8];
    for d in digests {
        out.extend_from_slice(d);
    }
    out
}

fn put_cache(path: &Path, value: Cached) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    cache.insert(path.to_path_buf(), (g, value));
}

/// 사용자가 직접 «다시 확인»을 누를 때 실패 백오프 캐시만 지워 즉시 키체인을 다시 조회한다.
pub(crate) fn invalidate_failed(path: &Path) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(cache.get(path), Some((_, Cached::Failed(_)))) {
        cache.remove(path);
    }
}

fn head(path: &Path) -> Result<Option<Vec<[u8; 32]>>, String> {
    let started = {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, hit)) = cache.get(path) {
            match hit {
                Cached::Absent => return Ok(None),
                Cached::Present(list) => return Ok(Some(list.clone())),
                Cached::Failed(at) if at.elapsed() < RETRY => return Err(unavailable()),
                Cached::Failed(_) => {}
            }
        }
        GEN.load(Ordering::SeqCst)
    };
    // 키체인 호출은 사용자 확인을 기다릴 수 있으므로 캐시 잠금 밖에서 한다.
    let loaded = match crate::secure_store::get(&account(path)) {
        Ok(None) => Cached::Absent,
        // 형식이 깨진 기준점은 어떤 파일도 받아들이지 않는다.
        Ok(Some(raw)) => Cached::Present(decode(&raw).unwrap_or_default()),
        Err(_) => Cached::Failed(Instant::now()),
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let chosen = match cache.get(path) {
        Some((g, hit)) if *g > started && !matches!(hit, Cached::Failed(_)) => hit.clone(),
        _ => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            cache.insert(path.to_path_buf(), (g, loaded.clone()));
            loaded
        }
    };
    match chosen {
        Cached::Absent => Ok(None),
        Cached::Present(list) => Ok(Some(list)),
        Cached::Failed(_) => Err(unavailable()),
    }
}

/// 디스크에서 읽은 원문(`None` = 파일 없음)을 기준점과 대조한다. 보안 저장소 오류는 `Err`.
pub(crate) fn check(path: &Path, bytes: Option<&[u8]>) -> Result<Check, String> {
    Ok(match (head(path)?, bytes) {
        (None, None) => Check::Fresh,
        (None, Some(_)) => Check::Unanchored,
        (Some(list), Some(b)) if list.contains(&digest(b)) => Check::Verified,
        (Some(_), _) => Check::Broken,
    })
}

/// 기준점을 먼저 «이전 또는 새 내용» 으로 넓힌 뒤 파일을 쓰고, 쓰기가 끝나면 새 내용으로 좁힌다.
/// 교체 전 실패(`NotWritten`)는 이전 기준점으로 되돌리고, 불확실 실패(`Uncertain`)는 넓힌 기준점을 유지한다.
pub(crate) fn commit<E>(
    path: &Path,
    bytes: &[u8],
    write: impl FnOnce() -> Result<(), WriteErr<E>>,
    store_err: impl Fn(String) -> E,
) -> Result<(), E> {
    commit_inner(path, bytes, true, write, store_err)
}

/// 기존 디스크 파일이 신뢰할 수 없는 상태(손상·비기준점 위조)일 때 기존 파일 해시를 기준점에 끼우지 않고 새 내용으로만 교체한다.
pub(crate) fn commit_replace<E>(
    path: &Path,
    bytes: &[u8],
    write: impl FnOnce() -> Result<(), WriteErr<E>>,
    store_err: impl Fn(String) -> E,
) -> Result<(), E> {
    commit_inner(path, bytes, false, write, store_err)
}

fn commit_inner<E>(
    path: &Path,
    bytes: &[u8],
    keep_old: bool,
    write: impl FnOnce() -> Result<(), WriteErr<E>>,
    store_err: impl Fn(String) -> E,
) -> Result<(), E> {
    let next = digest(bytes);
    let mut pending = vec![next];
    let current = head(path).map_err(&store_err)?;
    // 정상 파일 갱신일 때만 기존 허용 사본을 넓힌 기준점에 함께 남긴다.
    if keep_old {
        if let Ok(old) = std::fs::read(path) {
            let old = digest(&old);
            if old != next && current.as_ref().is_none_or(|list| list.contains(&old)) {
                pending.push(old);
            }
        }
    }
    let key = account(path);
    if crate::secure_store::set(&key, &encode(&pending)).is_err() {
        put_cache(path, Cached::Failed(Instant::now()));
        return Err(store_err(unavailable()));
    }
    put_cache(path, Cached::Present(pending));
    match write() {
        Ok(()) => {
            if keep_old {
                if crate::secure_store::set(&key, &encode(&[next])).is_ok() {
                    put_cache(path, Cached::Present(vec![next]));
                } else {
                    eprintln!(
                        "[integrity] 기준점 좁히기 실패(넓힌 기준점 유지): {}",
                        path.display()
                    );
                }
            }
            Ok(())
        }
        Err(WriteErr::NotWritten(e)) => {
            restore_previous(path, &key, current);
            Err(e)
        }
        Err(WriteErr::Uncertain(e)) => {
            // 교체 전용 경로에서 불확실 실패 시에도 이전 기준점이 있었으면 복원해 손상 차단이 풀리지 않게 한다.
            if !keep_old {
                restore_previous(path, &key, current);
            }
            Err(e)
        }
    }
}

fn restore_previous(path: &Path, key: &str, previous: Option<Vec<[u8; 32]>>) {
    match previous {
        None => {
            let _ = forget(path);
        }
        Some(list) if !list.is_empty() => {
            if crate::secure_store::set(key, &encode(&list)).is_ok() {
                put_cache(path, Cached::Present(list));
            }
        }
        Some(_) => {}
    }
}

/// 파일 기준점을 지운다(손상 장부를 새로 시작할 때만).
pub(crate) fn forget(path: &Path) -> Result<(), String> {
    crate::secure_store::delete(&account(path)).map_err(|_| unavailable())?;
    put_cache(path, Cached::Absent);
    Ok(())
}

/// 테스트에서 메모리 기준점 캐시를 비운다.
#[cfg(test)]
pub(crate) fn clear_cache() {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (crate::store::test_dir::Guard, std::path::PathBuf) {
        let guard = crate::store::test_dir::use_temp("integrity");
        let path = guard.0.join("f.json");
        (guard, path)
    }

    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        commit(
            path,
            bytes,
            || {
                crate::store::write_atomic(&path.to_path_buf(), bytes)
                    .map_err(WriteErr::Uncertain)
            },
            |e| e,
        )
    }

    #[test]
    fn first_run_and_legacy_files_are_told_apart_from_missing_ones() {
        let (_g, path) = temp();
        assert_eq!(check(&path, None).unwrap(), Check::Fresh);
        assert_eq!(check(&path, Some(b"old")).unwrap(), Check::Unanchored);
        write(&path, b"a").unwrap();
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
        assert_eq!(check(&path, None).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Broken);
    }

    #[test]
    fn earlier_copies_are_rejected_after_a_new_write() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        write(&path, b"b").unwrap();
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn an_interrupted_write_accepts_either_content() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        let r: Result<(), String> = commit(
            &path,
            b"b",
            || Err(WriteErr::Uncertain("멈춤".into())),
            |e| e,
        );
        assert!(r.is_err());
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn first_write_not_written_does_not_leave_orphan_checkpoint() {
        let (_g, path) = temp();
        let r: Result<(), String> = commit(
            &path,
            b"a",
            || Err(WriteErr::NotWritten("공간 부족".into())),
            |e| e,
        );
        assert!(r.is_err());
        assert_eq!(check(&path, None).unwrap(), Check::Fresh);
    }

    #[test]
    fn commit_replace_never_includes_preplanted_unanchored_file() {
        let (_g, path) = temp();
        std::fs::write(&path, b"forged").unwrap();
        commit_replace(
            &path,
            b"clean",
            || {
                crate::store::write_atomic(&path.to_path_buf(), b"clean")
                    .map_err(WriteErr::NotWritten)
            },
            |e| e,
        )
        .unwrap();
        assert_eq!(check(&path, Some(b"forged")).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"clean")).unwrap(), Check::Verified);
    }

    #[test]
    fn a_tampered_copy_is_not_accepted_alongside_a_new_write() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        std::fs::write(&path, b"x").unwrap();
        let r: Result<(), String> = commit(
            &path,
            b"b",
            || Err(WriteErr::Uncertain("멈춤".into())),
            |e| e,
        );
        assert!(r.is_err());
        assert_eq!(check(&path, Some(b"x")).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn store_failures_block_reads_and_writes() {
        let (_g, path) = temp();
        crate::secure_store::set_failing(true);
        assert!(check(&path, None).is_err());
        assert!(write(&path, b"a").is_err());
        assert!(!path.exists());
        crate::secure_store::set_failing(false);
    }

    #[test]
    fn a_malformed_head_accepts_nothing() {
        let (_g, path) = temp();
        crate::secure_store::set(&account(&path), b"\x01\x05xx").unwrap();
        assert_eq!(check(&path, Some(b"")).unwrap(), Check::Broken);
    }
}
