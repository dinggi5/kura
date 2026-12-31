// 파일 무결성 기준점 — 마지막으로 쓴 파일 다이제스트를 앱 폴더 밖 보안 저장소에 둔다.
// 파일만 지우거나 예전 사본으로 되돌리거나 데이터 폴더(`.kura`/`.jigap`)를 바꿔치기해도
// 기준점과 어긋나 최초 실행과 구분된다. 서명된 봉인 기준이 있는 지갑은 기준점을 K_cp로 인증한다.

mod codec;
mod keys;
mod load;
mod migrate;

use crate::i18n::ts;
use keys::{account, legacy_accounts};
use load::{auth, Auth};
pub(crate) use migrate::migrate_legacy_heads;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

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

// 같은 계정이라도 인증 기준(커밋먼트)이 바뀌면 다른 항목으로 본다.
#[derive(Hash, PartialEq, Eq, Clone)]
struct CacheKey {
    scope: CacheScope,
    account: String,
    commit: Option<[u8; 32]>,
}

static GEN: AtomicU64 = AtomicU64::new(0);
static CACHE: LazyLock<Mutex<HashMap<CacheKey, (u64, Cached)>>> = LazyLock::new(Default::default);
// v1 → v2 기준 전환(마이그레이션 + 봉인 기준 캐시 교체)과 장부 읽기·쓰기를 직렬화한다.
// 락 순서: (SPEND_LOCK | LEDGER_LOCK | PINS_LOCK) → seal::WRITER → TRANSITION → CACHE.
static TRANSITION: RwLock<()> = RwLock::new(());

pub(crate) fn with_transition_lock<T>(f: impl FnOnce() -> T) -> T {
    let _g = TRANSITION.write().unwrap_or_else(|e| e.into_inner());
    f()
}

pub(crate) fn unavailable() -> String {
    if cfg!(windows) {
        return ts!(
            "Windows 자격 증명 관리자에서 장부 기준점을 확인하지 못해 결제를 멈췄습니다.",
            "Payments are paused because the ledger checkpoint in Windows Credential Manager couldn't be verified."
        )
        .into();
    }
    ts!(
        "키체인에서 장부 기준점을 확인하지 못해 결제를 멈췄습니다.",
        "Payments are paused because the ledger checkpoint in Keychain couldn't be verified."
    )
    .into()
}

#[cfg(test)]
fn current_scope() -> CacheScope {
    crate::store::test_dir::get()
        .map_or_else(|| CacheScope::Thread(std::thread::current().id()), CacheScope::Dir)
}

fn cache_key(path: &Path, commit: Option<[u8; 32]>) -> CacheKey {
    #[cfg(test)]
    let scope = current_scope();
    #[cfg(not(test))]
    let scope = ();
    CacheKey {
        scope,
        account: account(path),
        commit,
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn cache() -> std::sync::MutexGuard<'static, HashMap<CacheKey, (u64, Cached)>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

fn put_cache(path: &Path, commit: Option<[u8; 32]>, value: Cached) {
    let mut all = cache();
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    all.insert(cache_key(path, commit), (g, value));
}

fn same_scope(a: &CacheScope, b: &CacheScope) -> bool {
    #[cfg(test)]
    {
        a == b
    }
    #[cfg(not(test))]
    {
        let _ = (a, b);
        true
    }
}

/// 기준 형식과 무관하게 이 파일의 캐시 항목을 지운다.
fn drop_cache(path: &Path, only_failed: bool) {
    let probe = cache_key(path, None);
    cache().retain(|k, (_, v)| {
        !(same_scope(&k.scope, &probe.scope)
            && k.account == probe.account
            && (!only_failed || matches!(v, Cached::Failed(_))))
    });
}

/// 사용자가 직접 «다시 확인»을 누를 때 실패 백오프 캐시만 지워 즉시 키체인을 다시 조회한다.
/// 봉인 기준과 K_cp의 백오프도 함께 지워 세 단계가 모두 바로 다시 시도된다.
pub(crate) fn invalidate_failed(path: &Path) {
    drop_cache(path, true);
    crate::seal::anchor::invalidate_failed_all();
    if let Ok(owner) = crate::wallet::identity::current_root_owner() {
        crate::checkpoint_key::invalidate_failed(&owner);
    }
}

fn head(path: &Path, auth: &Auth) -> Result<Option<Vec<[u8; 32]>>, String> {
    let ckey = cache_key(path, auth.commit());
    let started = {
        let all = cache();
        if let Some((_, hit)) = all.get(&ckey) {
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
    let loaded = auth.load(path);
    let mut all = cache();
    let chosen = match all.get(&ckey) {
        Some((g, hit)) if *g > started && !matches!(hit, Cached::Failed(_)) => hit.clone(),
        _ => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            all.insert(ckey, (g, loaded.clone()));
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
    let _t = TRANSITION.read().unwrap_or_else(|e| e.into_inner());
    let auth = auth()?;
    // 서명된 기준이 있어야 할 지갑에서 기준이나 K_cp가 사라지면 최초 실행으로 보지 않는다.
    if matches!(auth, Auth::Broken) {
        return Ok(Check::Broken);
    }
    Ok(match (head(path, &auth)?, bytes) {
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
    let _t = TRANSITION.read().unwrap_or_else(|e| e.into_inner());
    let auth = auth().map_err(&store_err)?;
    if matches!(auth, Auth::Broken) {
        return Err(store_err(unavailable()));
    }
    let commit = auth.commit();
    let next = digest(bytes);
    let mut pending = vec![next];
    let current = head(path, &auth).map_err(&store_err)?;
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
    if crate::secure_store::set(&key, &auth.encode(path, &pending)).is_err() {
        put_cache(path, commit, Cached::Failed(Instant::now()));
        return Err(store_err(unavailable()));
    }
    put_cache(path, commit, Cached::Present(pending));
    match write() {
        Ok(()) => {
            if keep_old {
                if crate::secure_store::set(&key, &auth.encode(path, &[next])).is_ok() {
                    put_cache(path, commit, Cached::Present(vec![next]));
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
            restore_previous(path, &auth, current);
            Err(e)
        }
        Err(WriteErr::Uncertain(e)) => {
            // 교체 전용 경로에서 불확실 실패 시에도 이전 기준점이 있었으면 복원해 손상 차단이 풀리지 않게 한다.
            if !keep_old {
                restore_previous(path, &auth, current);
            }
            Err(e)
        }
    }
}

fn restore_previous(path: &Path, auth: &Auth, previous: Option<Vec<[u8; 32]>>) {
    match previous {
        None => {
            let _ = forget_locked(path);
        }
        Some(list) => {
            if crate::secure_store::set(&account(path), &auth.encode(path, &list)).is_ok() {
                put_cache(path, auth.commit(), Cached::Present(list));
            }
        }
    }
}

/// 파일 기준점을 지운다(손상 장부를 새로 시작할 때만). 구버전 경로 해시 기준점도 함께 정리한다.
pub(crate) fn forget(path: &Path) -> Result<(), String> {
    let _t = TRANSITION.read().unwrap_or_else(|e| e.into_inner());
    forget_locked(path)
}

fn forget_locked(path: &Path) -> Result<(), String> {
    for legacy in legacy_accounts(path) {
        crate::secure_store::delete(&legacy).map_err(|_| unavailable())?;
    }
    crate::secure_store::delete(&account(path)).map_err(|_| unavailable())?;
    drop_cache(path, false);
    Ok(())
}

/// 테스트에서 현재 활성 테스트 폴더(또는 스레드)의 메모리 기준점 캐시만 비운다.
#[cfg(test)]
pub(crate) fn clear_cache() {
    let scope = current_scope();
    cache().retain(|k, _| k.scope != scope);
}

/// 테스트 폴더 정리 시 해당 폴더의 기준점 캐시만 제거한다.
#[cfg(test)]
pub(crate) fn clear_cache_for_dir(dir: &Path) {
    cache().retain(|k, _| !matches!(&k.scope, CacheScope::Dir(p) if p == dir));
}

#[cfg(test)]
mod tests;
