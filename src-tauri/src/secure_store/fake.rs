// 테스트 전용 인메모리 보안 저장소.
// 임시 폴더별로 항목을 나눠 같은 스레드 안의 여러 지갑 시나리오가 서로 섞이지 않게 한다.

use super::{StoreTier, StoredItem};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

thread_local!(static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
thread_local!(static PROTECTED_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// 현재 스레드의 테스트 보안 저장소가 모든 요청에 실패하게 한다.
pub(crate) fn set_failing(on: bool) {
    FAIL.set(on);
    crate::integrity::clear_cache();
    crate::checkpoint_key::clear_cache();
    crate::seal::anchor_forget_cache_for_test();
}

/// 테스트에서 실패 백오프 캐시를 유지한 채 저장소 오류만 켠다/끈다.
pub(crate) fn set_failing_keep_cache(on: bool) {
    FAIL.set(on);
}

/// 현재 스레드를 데이터 보호 키체인이 있는 배포본처럼 동작하게 한다.
pub(crate) fn set_protected_mode(on: bool) {
    PROTECTED_MODE.set(on);
}

fn check_fail() -> Result<(), String> {
    if FAIL.get() {
        return Err("주입된 보안 저장소 오류".into());
    }
    Ok(())
}

pub(crate) fn is_protected() -> bool {
    PROTECTED_MODE.get()
}

#[derive(Hash, PartialEq, Eq)]
enum Scope {
    Dir(std::path::PathBuf),
    Thread(std::thread::ThreadId),
}

type Key = (Scope, String);

#[derive(Default)]
struct Items {
    protected: HashMap<Key, Vec<u8>>,
    legacy: HashMap<Key, Vec<u8>>,
}

static ITEMS: LazyLock<Mutex<Items>> = LazyLock::new(Default::default);

fn scope() -> Scope {
    crate::store::test_dir::get()
        .map_or_else(|| Scope::Thread(std::thread::current().id()), Scope::Dir)
}

fn key(account: &str) -> Key {
    (scope(), account.into())
}

fn items() -> std::sync::MutexGuard<'static, Items> {
    ITEMS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn get(account: &str) -> Result<Option<StoredItem>, String> {
    check_fail()?;
    let all = items();
    let k = key(account);
    if is_protected() {
        if let Some(bytes) = all.protected.get(&k) {
            return Ok(Some(StoredItem {
                bytes: bytes.clone(),
                tier: StoreTier::Protected,
            }));
        }
    }
    Ok(all.legacy.get(&k).map(|bytes| StoredItem {
        bytes: bytes.clone(),
        tier: StoreTier::Legacy,
    }))
}

pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
    check_fail()?;
    let mut all = items();
    let k = key(account);
    if is_protected() {
        all.legacy.remove(&k);
        all.protected.insert(k, bytes.to_vec());
    } else {
        all.legacy.insert(k, bytes.to_vec());
    }
    Ok(())
}

pub(crate) fn delete(account: &str) -> Result<(), String> {
    check_fail()?;
    let mut all = items();
    let k = key(account);
    all.protected.remove(&k);
    all.legacy.remove(&k);
    Ok(())
}

/// 다른 프로세스가 로그인 키체인 항목을 덮어쓰거나 먼저 만든 상황.
pub(crate) fn plant_legacy(account: &str, bytes: &[u8]) {
    items().legacy.insert(key(account), bytes.to_vec());
}

/// 다른 프로세스가 로그인 키체인 항목을 지운 상황.
pub(crate) fn delete_legacy(account: &str) {
    items().legacy.remove(&key(account));
}

pub(crate) fn get_protected_raw(account: &str) -> Option<Vec<u8>> {
    items().protected.get(&key(account)).cloned()
}

pub(crate) fn get_legacy_raw(account: &str) -> Option<Vec<u8>> {
    items().legacy.get(&key(account)).cloned()
}

/// 테스트 폴더 정리 시 해당 폴더에 묶인 가상 키체인 항목만 제거한다.
pub(crate) fn clear_dir(dir: &std::path::Path) {
    let mut all = items();
    all.protected
        .retain(|(s, _), _| !matches!(s, Scope::Dir(p) if p == dir));
    all.legacy
        .retain(|(s, _), _| !matches!(s, Scope::Dir(p) if p == dir));
}
