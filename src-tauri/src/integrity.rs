// 파일 무결성 기준점 — 마지막으로 쓴 파일 다이제스트를 앱 폴더 밖 보안 저장소에 둔다.
// 파일만 지우거나 예전 사본으로 되돌리거나 데이터 폴더(`.kura`/`.jigap`)를 바꿔치기해도
// 기준점과 어긋나 최초 실행과 구분된다.

use crate::i18n::ts;
use crate::policy::{DATA_DIR_NAME, LEGACY_DIR_NAME};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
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

#[cfg(test)]
#[derive(Hash, PartialEq, Eq, Clone)]
enum CacheScope {
    Dir(std::path::PathBuf),
    Thread(std::thread::ThreadId),
}

#[cfg(not(test))]
type CacheScope = ();

#[derive(Hash, PartialEq, Eq, Clone)]
struct CacheKey {
    scope: CacheScope,
    account: String,
}

static GEN: AtomicU64 = AtomicU64::new(0);
static CACHE: LazyLock<Mutex<HashMap<CacheKey, (u64, Cached)>>> = LazyLock::new(Default::default);

pub(crate) fn unavailable() -> String {
    ts!(
        "키체인에서 장부 기준점을 확인하지 못해 결제를 멈췄습니다.",
        "Payments are paused because the ledger checkpoint in Keychain couldn't be verified."
    )
    .into()
}

/// 데이터 폴더명(`.kura`/`.jigap`)과 무관한 논리 파일명 기반 키체인 계정(폴더 전환 우회 차단).
fn account(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    format!("file-head:v2:{name}")
}

/// 구버전(v0.8.0)이 기록한 전체 경로 해시 기반 키체인 계정.
fn legacy_account_for_path(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    format!("file-head:{}", alloy::primitives::hex::encode(&digest[..16]))
}

/// 현재 경로와 형제 데이터 폴더(`.kura` ↔ `.jigap`)의 구버전 키체인 계정 목록.
fn legacy_accounts(path: &Path) -> Vec<String> {
    let mut keys = vec![legacy_account_for_path(path)];
    if let (Some(name), Some(parent)) = (path.file_name(), path.parent()) {
        let sibling_dir = match parent.file_name().and_then(|n| n.to_str()) {
            Some(DATA_DIR_NAME) => Some(LEGACY_DIR_NAME),
            Some(LEGACY_DIR_NAME) => Some(DATA_DIR_NAME),
            _ => None,
        };
        if let (Some(sibling_name), Some(home)) = (sibling_dir, parent.parent()) {
            let sibling_key = legacy_account_for_path(&home.join(sibling_name).join(name));
            if !keys.contains(&sibling_key) {
                keys.push(sibling_key);
            }
        }
    }
    keys
}

fn cache_key(path: &Path) -> CacheKey {
    #[cfg(test)]
    let scope = crate::store::test_dir::get()
        .map_or_else(|| CacheScope::Thread(std::thread::current().id()), CacheScope::Dir);
    #[cfg(not(test))]
    let scope = ();
    CacheKey {
        scope,
        account: account(path),
    }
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
    cache.insert(cache_key(path), (g, value));
}

/// 사용자가 직접 «다시 확인»을 누를 때 실패 백오프 캐시만 지워 즉시 키체인을 다시 조회한다.
pub(crate) fn invalidate_failed(path: &Path) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let key = cache_key(path);
    if matches!(cache.get(&key), Some((_, Cached::Failed(_)))) {
        cache.remove(&key);
    }
}

fn load_from_store(path: &Path) -> Cached {
    match crate::secure_store::get(&account(path)) {
        // 형식이 깨진 기준점은 어떤 파일도 받아들이지 않는다.
        Ok(Some(raw)) => return Cached::Present(decode(&raw).unwrap_or_default()),
        Err(_) => return Cached::Failed(Instant::now()),
        Ok(None) => {}
    }
    // 신규 v2 기준점이 없으면 구버전 경로 해시 기준점(`.jigap`/`.kura` 양쪽)을 확인해 전환 우회를 막는다.
    let mut legacy_found: Vec<Vec<[u8; 32]>> = Vec::new();
    for key in legacy_accounts(path) {
        match crate::secure_store::get(&key) {
            Ok(None) => {}
            Ok(Some(raw)) => legacy_found.push(decode(&raw).unwrap_or_default()),
            Err(_) => return Cached::Failed(Instant::now()),
        }
    }
    match legacy_found.as_slice() {
        [] => Cached::Absent,
        [only] => Cached::Present(only.clone()),
        [first, rest @ ..] if rest.iter().all(|other| other == first) => {
            Cached::Present(first.clone())
        }
        // 서로 다른 구버전 기준점이 공존하면 어떤 파일도 신뢰하지 않는다.
        _ => Cached::Present(Vec::new()),
    }
}

fn head(path: &Path) -> Result<Option<Vec<[u8; 32]>>, String> {
    let ckey = cache_key(path);
    let started = {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, hit)) = cache.get(&ckey) {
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
    let loaded = load_from_store(path);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let chosen = match cache.get(&ckey) {
        Some((g, hit)) if *g > started && !matches!(hit, Cached::Failed(_)) => hit.clone(),
        _ => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            cache.insert(ckey, (g, loaded.clone()));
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
        Some(list) => {
            if crate::secure_store::set(key, &encode(&list)).is_ok() {
                put_cache(path, Cached::Present(list));
            }
        }
    }
}

/// 파일 기준점을 지운다(손상 장부를 새로 시작할 때만). 구버전 경로 해시 기준점도 함께 정리한다.
pub(crate) fn forget(path: &Path) -> Result<(), String> {
    for legacy in legacy_accounts(path) {
        crate::secure_store::delete(&legacy).map_err(|_| unavailable())?;
    }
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
#[path = "integrity_tests.rs"]
mod tests;
