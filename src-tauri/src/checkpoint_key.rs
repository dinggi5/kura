// 장부 기준점 인증 키(K_cp). 키 자체는 키체인에만 두고, 서명된 봉인 기준에는 공개 커밋먼트만 남긴다.
// 다른 프로세스가 키를 지우거나 바꾸면 커밋먼트와 어긋나 기준점을 하나도 받아들이지 않는다.
use crate::{
    policy::WalletOwner,
    secure_store::{self, StoreTier, StoredItem},
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const BLOCK: usize = 64;
/// 키체인 접근에 실패하면 잠시 뒤 다시 묻는다. 상시 폴링이 확인 창을 반복 띄우지 않게 한다.
const RETRY: Duration = Duration::from_secs(30);

/// RFC 2104 HMAC-SHA256.
pub(crate) fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut block = Zeroizing::new([0u8; BLOCK]);
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut pad = Zeroizing::new([0u8; BLOCK]);
    for (p, b) in pad.iter_mut().zip(block.iter()) {
        *p = b ^ 0x36;
    }
    let inner: [u8; 32] = Sha256::new()
        .chain_update(&pad[..])
        .chain_update(msg)
        .finalize()
        .into();
    for (p, b) in pad.iter_mut().zip(block.iter()) {
        *p = b ^ 0x5c;
    }
    Sha256::new()
        .chain_update(&pad[..])
        .chain_update(inner)
        .finalize()
        .into()
}

/// 앞쪽 일치 길이가 시간으로 새지 않도록 끝까지 비교한다.
pub(crate) fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

/// 봉인 기준에 남기는 공개 커밋먼트.
pub(crate) fn key_commit(key: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"Kura/checkpoint-key/v1\0")
        .chain_update(key)
        .finalize()
        .into()
}

fn account(owner: &WalletOwner) -> String {
    format!("checkpoint-key:{owner}")
}

pub(crate) enum KeyState {
    Valid(Zeroizing<[u8; 32]>),
    /// 키체인에 키가 없다.
    Missing,
    /// 키가 있지만 기준의 커밋먼트와 다르다(위조·교체).
    Mismatch,
}

#[derive(Clone)]
enum CachedKey {
    Valid(Zeroizing<[u8; 32]>),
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

type CacheKey = (CacheScope, String);

static GEN: AtomicU64 = AtomicU64::new(0);
static CACHE: LazyLock<Mutex<HashMap<CacheKey, (u64, CachedKey)>>> =
    LazyLock::new(Default::default);

#[cfg(test)]
fn current_scope() -> CacheScope {
    crate::store::test_dir::get()
        .map_or_else(|| CacheScope::Thread(std::thread::current().id()), CacheScope::Dir)
}

fn cache_key(owner: &WalletOwner) -> CacheKey {
    #[cfg(test)]
    let scope = current_scope();
    #[cfg(not(test))]
    let scope = ();
    (scope, account(owner))
}

fn cache() -> std::sync::MutexGuard<'static, HashMap<CacheKey, (u64, CachedKey)>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

fn put(owner: &WalletOwner, value: CachedKey) {
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    cache().insert(cache_key(owner), (g, value));
}

/// 읽는 사이 새 키가 기록됐으면 오래된 읽기 결과로 덮지 않는다.
fn put_if_current(owner: &WalletOwner, started: u64, value: Option<CachedKey>) {
    let mut all = cache();
    let key = cache_key(owner);
    if all.get(&key).is_some_and(|(g, _)| *g > started) {
        return;
    }
    match value {
        Some(v) => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            all.insert(key, (g, v));
        }
        None => {
            all.remove(&key);
        }
    }
}

fn read_and_verify(
    owner: &WalletOwner,
    expected_commit: &[u8; 32],
    started: u64,
) -> Result<KeyState, String> {
    // 키체인 호출은 사용자 확인을 기다릴 수 있으므로 캐시 잠금 밖에서 한다.
    let stored = match secure_store::get(&account(owner)) {
        Err(e) => {
            put_if_current(owner, started, Some(CachedKey::Failed(Instant::now())));
            return Err(e);
        }
        Ok(None) => {
            put_if_current(owner, started, None);
            return Ok(KeyState::Missing);
        }
        Ok(Some(stored)) => stored,
    };
    let StoredItem { bytes, tier } = stored;
    let bytes = Zeroizing::new(bytes);
    let key = match <[u8; 32]>::try_from(bytes.as_slice()) {
        Ok(raw) => Zeroizing::new(raw),
        Err(_) => {
            put_if_current(owner, started, None);
            return Ok(KeyState::Mismatch);
        }
    };
    if !ct_eq(&key_commit(&key), expected_commit) {
        put_if_current(owner, started, None);
        return Ok(KeyState::Mismatch);
    }
    // 이전 판이 로그인 키체인에 둔 키는 보호 키체인으로 옮겨 다른 프로세스가 지우지 못하게 한다.
    if secure_store::is_protected() && tier == StoreTier::Legacy {
        let _ = secure_store::set(&account(owner), &key[..]);
    }
    put_if_current(owner, started, Some(CachedKey::Valid(key.clone())));
    Ok(KeyState::Valid(key))
}

/// 키체인의 K_cp를 읽어 봉인 기준의 커밋먼트와 대조한다. 키체인 오류만 `Err`.
pub(crate) fn load_verified(
    owner: &WalletOwner,
    expected_commit: &[u8; 32],
) -> Result<KeyState, String> {
    let started = {
        let all = cache();
        match all.get(&cache_key(owner)) {
            Some((_, CachedKey::Valid(key))) if ct_eq(&key_commit(key), expected_commit) => {
                return Ok(KeyState::Valid(key.clone()));
            }
            Some((_, CachedKey::Failed(at))) if at.elapsed() < RETRY => {
                return Err(crate::integrity::unavailable());
            }
            _ => {}
        }
        GEN.load(Ordering::SeqCst)
    };
    read_and_verify(owner, expected_commit, started)
}

/// 쓰기 직전 전용 조회. 실패 백오프를 무시하고 키체인을 직접 다시 읽어 일시 오류 뒤 K_cp 파괴 회전을 막는다.
pub(crate) fn load_verified_fresh(
    owner: &WalletOwner,
    expected_commit: &[u8; 32],
) -> Result<KeyState, String> {
    let started = {
        let all = cache();
        if let Some((_, CachedKey::Valid(key))) = all.get(&cache_key(owner)) {
            if ct_eq(&key_commit(key), expected_commit) {
                return Ok(KeyState::Valid(key.clone()));
            }
        }
        GEN.load(Ordering::SeqCst)
    };
    read_and_verify(owner, expected_commit, started)
}

/// 봉인 기준을 새로 쓸 때 쓸 K_cp. 같은 지갑의 검증된 키는 그대로 쓰고, 없거나 어긋나면 새로 만든다.
pub(crate) fn ensure_for_anchor(
    owner: &WalletOwner,
    existing_commit: Option<&[u8; 32]>,
) -> Result<([u8; 32], Zeroizing<[u8; 32]>), String> {
    if let Some(commit) = existing_commit {
        if let KeyState::Valid(key) = load_verified(owner, commit)? {
            return Ok((*commit, key));
        }
    }
    let mut key = Zeroizing::new([0u8; 32]);
    while *key == [0u8; 32] {
        rand::rngs::OsRng.fill_bytes(&mut key[..]);
    }
    if let Err(e) = secure_store::set(&account(owner), &key[..]) {
        // 세대를 올려 락 밖에서 진행 중이던 오래된 읽기가 이전 키를 다시 캐시하지 못하게 한다.
        put(owner, CachedKey::Failed(Instant::now()));
        return Err(e);
    }
    put(owner, CachedKey::Valid(key.clone()));
    Ok((key_commit(&key), key))
}

/// 봉인 기준 저장이 실패했을 때 방금 교체한 K_cp를 이전 키로 되돌려 분할 상태를 막는다.
pub(crate) fn restore_for_anchor(owner: &WalletOwner, previous: &Zeroizing<[u8; 32]>) {
    if secure_store::set(&account(owner), &previous[..]).is_ok() {
        put(owner, CachedKey::Valid(previous.clone()));
    } else {
        put(owner, CachedKey::Failed(Instant::now()));
    }
}

/// 사용자가 직접 «다시 확인»을 누를 때 실패 백오프만 지운다.
pub(crate) fn invalidate_failed(owner: &WalletOwner) {
    let mut all = cache();
    let key = cache_key(owner);
    if matches!(all.get(&key), Some((_, CachedKey::Failed(_)))) {
        all.remove(&key);
    }
}

/// 테스트에서 현재 활성 테스트 폴더(또는 스레드)의 메모리 키 캐시만 비운다.
#[cfg(test)]
pub(crate) fn clear_cache() {
    let scope = current_scope();
    cache().retain(|(s, _), _| *s != scope);
}

/// 테스트 폴더 정리 시 해당 폴더의 키 캐시만 제거한다.
#[cfg(test)]
pub(crate) fn clear_cache_for_dir(dir: &std::path::Path) {
    cache().retain(|(s, _), _| !matches!(s, CacheScope::Dir(p) if p == dir));
}

#[cfg(test)]
pub(crate) fn account_for_test(owner: &WalletOwner) -> String {
    account(owner)
}

#[cfg(test)]
#[path = "checkpoint_key_tests.rs"]
mod tests;
