// RPC URL마다 HTTP 커넥션을 재사용하고 Multicall3 바이트코드 확인 결과를 짧게 기억한다.
// 정책 세대가 바뀌거나 전송 계층이 끊기면 커넥션과 확인 결과를 함께 버린다.
use alloy::providers::RootProvider;
use alloy::rpc::client::ClientBuilder;
use alloy::transports::{
    http::reqwest, RpcError, TransportError, TransportErrorKind, TransportResult,
};
use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
#[cfg(test)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const MAX_POOLS: usize = 8;
const POOL_IDLE: Duration = Duration::from_secs(600);
const VERIFIED_TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    url: String,
    policy_epoch: u64,
    #[cfg(test)]
    test_dir: Option<PathBuf>,
}

impl PoolKey {
    fn new(url: &str, policy_epoch: u64) -> Self {
        Self {
            url: url.to_string(),
            policy_epoch,
            #[cfg(test)]
            test_dir: crate::store::test_dir::get(),
        }
    }

    // 병렬 테스트가 서로의 풀을 정리하지 않도록 같은 임시 폴더끼리만 비교한다.
    #[cfg(test)]
    fn same_scope(&self, other: &PoolKey) -> bool {
        self.test_dir == other.test_dir
    }

    #[cfg(not(test))]
    fn same_scope(&self, _other: &PoolKey) -> bool {
        true
    }

    fn superseded_by(&self, key: &PoolKey) -> bool {
        self.same_scope(key) && self.policy_epoch != key.policy_epoch
    }
}

struct PoolEntry {
    provider: RootProvider,
    last_used: Instant,
}

#[derive(Default)]
struct PoolState {
    pools: HashMap<PoolKey, PoolEntry>,
    verified_mc3: HashMap<(PoolKey, u64), Instant>,
}

impl PoolState {
    fn retain(&mut self, keep: impl Fn(&PoolKey) -> bool) {
        self.pools.retain(|k, _| keep(k));
        self.verified_mc3.retain(|(k, _), _| keep(k));
    }

    fn sweep(&mut self, key: &PoolKey, now: Instant) {
        self.pools
            .retain(|k, e| now.duration_since(e.last_used) < POOL_IDLE && !k.superseded_by(key));
        self.verified_mc3
            .retain(|(k, _), at| now.duration_since(*at) < VERIFIED_TTL && !k.superseded_by(key));
    }

    fn evict_oldest(&mut self) {
        while self.pools.len() >= MAX_POOLS {
            let Some(oldest) = self
                .pools
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
            else {
                return;
            };
            self.pools.remove(&oldest);
            self.verified_mc3.retain(|(k, _), _| *k != oldest);
        }
    }
}

static STATE: LazyLock<Mutex<PoolState>> = LazyLock::new(Default::default);

fn state() -> MutexGuard<'static, PoolState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// 봉인이 막혔거나 이미 지난 정책 세대의 요청은 캐시를 지우지도 채우지도 못하게 한다.
fn is_current(policy_epoch: u64) -> bool {
    !crate::finance::FINANCE_GATE.seal_blocked()
        && crate::finance::FINANCE_GATE.policy_epoch() == policy_epoch
}

// URL마다 클라이언트를 따로 둬 무효화할 때 남은 TCP·TLS 커넥션까지 함께 끊는다.
fn client() -> TransportResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(4)
        .tcp_keepalive(Duration::from_secs(30))
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Kura")
        .build()
        .map_err(TransportErrorKind::custom)
}

/// HTTP(S) RPC 제공자를 돌려준다. 같은 URL·정책 세대면 기존 커넥션을 재사용한다.
pub(crate) fn provider(url: &str, policy_epoch: u64) -> TransportResult<RootProvider> {
    let parsed =
        reqwest::Url::parse(url).map_err(|_| TransportErrorKind::custom_str("invalid rpc url"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(TransportErrorKind::custom_str("unsupported rpc scheme"));
    }
    let key = PoolKey::new(url, policy_epoch);
    let current = is_current(policy_epoch);
    let now = Instant::now();
    if current {
        let mut s = state();
        s.sweep(&key, now);
        if let Some(entry) = s.pools.get_mut(&key) {
            entry.last_used = now;
            return Ok(entry.provider.clone());
        }
    }
    let fresh = RootProvider::new(ClientBuilder::default().http_with_client(client()?, parsed));
    if !current {
        return Ok(fresh);
    }
    let mut s = state();
    if !is_current(policy_epoch) {
        return Ok(fresh);
    }
    s.sweep(&key, now);
    if !s.pools.contains_key(&key) {
        s.evict_oldest();
    }
    let entry = s.pools.entry(key).or_insert(PoolEntry {
        provider: fresh,
        last_used: now,
    });
    Ok(entry.provider.clone())
}

pub(crate) fn is_multicall_verified(url: &str, chain_id: u64, policy_epoch: u64) -> bool {
    if !is_current(policy_epoch) {
        return false;
    }
    let key = PoolKey::new(url, policy_epoch);
    let mut s = state();
    s.sweep(&key, Instant::now());
    s.verified_mc3.contains_key(&(key, chain_id))
}

pub(crate) fn mark_multicall_verified(url: &str, chain_id: u64, policy_epoch: u64) {
    let key = PoolKey::new(url, policy_epoch);
    let mut s = state();
    if !is_current(policy_epoch) {
        return;
    }
    let now = Instant::now();
    s.sweep(&key, now);
    s.verified_mc3.insert((key, chain_id), now);
}

fn names_code(text: &str, code: &str) -> bool {
    text.match_indices(code).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + code.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_digit()) && !after.is_some_and(|c| c.is_ascii_digit())
    })
}

/// 커넥션을 버려야 하는 전송 오류인지 판정한다. JSON-RPC 오류와 속도 제한은 커넥션을 유지한다.
pub(crate) fn is_fatal_transport_error(e: &TransportError) -> bool {
    match e {
        RpcError::Transport(TransportErrorKind::HttpError(h)) => {
            h.status != 429 && (h.status >= 500 || h.status == 403 || h.status == 408)
        }
        RpcError::Transport(TransportErrorKind::Custom(err)) => {
            let text = err.to_string().to_ascii_lowercase();
            !(names_code(&text, "429")
                || text.contains("too many requests")
                || text.contains("rate limit"))
        }
        RpcError::Transport(TransportErrorKind::BackendGone)
        | RpcError::Transport(TransportErrorKind::NonRetryable(_)) => true,
        _ => false,
    }
}

pub(crate) fn invalidate_url(url: &str, policy_epoch: u64) {
    let key = PoolKey::new(url, policy_epoch);
    state().retain(|k| *k != key);
}

/// 봉인·설정 변경 뒤 모든 커넥션과 Multicall3 확인 결과를 버린다.
pub(crate) fn invalidate_all() {
    #[cfg(test)]
    {
        let dir = crate::store::test_dir::get();
        state().retain(|k| k.test_dir != dir);
    }
    #[cfg(not(test))]
    {
        let mut s = state();
        s.pools.clear();
        s.verified_mc3.clear();
    }
}

#[cfg(test)]
pub(crate) fn clear_for_dir(dir: &Path) {
    state().retain(|k| k.test_dir.as_deref() != Some(dir));
}

struct Slot<V> {
    id: u64,
    rx: watch::Receiver<Option<V>>,
}

/// 같은 키의 조회가 진행 중이면 그 결과를 함께 받는다. 끝난 결과는 남기지 않는다.
/// 작업을 따로 띄우지 않고 첫 호출자 안에서 실행해 스레드·작업 지역 문맥을 그대로 유지한다.
pub(crate) struct InFlight<K, V> {
    slots: Mutex<HashMap<K, Slot<V>>>,
}

static SLOT_ID: AtomicU64 = AtomicU64::new(1);

struct SlotGuard<'a, K: Eq + Hash, V> {
    slots: &'a Mutex<HashMap<K, Slot<V>>>,
    key: &'a K,
    id: u64,
    tx: Option<watch::Sender<Option<V>>>,
}

impl<K: Eq + Hash, V> SlotGuard<'_, K, V> {
    fn release(&mut self) -> Option<watch::Sender<Option<V>>> {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(self.key).is_some_and(|slot| slot.id == self.id) {
            map.remove(self.key);
        }
        self.tx.take()
    }
}

// 첫 호출자가 취소·패닉으로 끝나도 슬롯을 지워 기다리던 호출자가 다시 시도하게 한다.
impl<K: Eq + Hash, V> Drop for SlotGuard<'_, K, V> {
    fn drop(&mut self) {
        self.release();
    }
}

impl<K: Eq + Hash + Clone, V: Clone> InFlight<K, V> {
    pub(crate) fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) async fn run<F, Fut>(&self, key: K, run: F) -> V
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = V>,
    {
        let mut run = Some(run);
        loop {
            let waiting = {
                let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
                match map.get(&key) {
                    Some(slot) => Ok(slot.rx.clone()),
                    None => {
                        let (tx, rx) = watch::channel(None);
                        let id = SLOT_ID.fetch_add(1, Ordering::Relaxed);
                        map.insert(key.clone(), Slot { id, rx });
                        Err((tx, id))
                    }
                }
            };
            match waiting {
                Ok(mut rx) => {
                    if let Ok(value) = rx.wait_for(Option::is_some).await {
                        if let Some(value) = value.clone() {
                            return value;
                        }
                    }
                }
                Err((tx, id)) => {
                    let mut guard = SlotGuard {
                        slots: &self.slots,
                        key: &key,
                        id,
                        tx: Some(tx),
                    };
                    let task = run.take().expect("leader runs once");
                    let value = task().await;
                    if let Some(tx) = guard.release() {
                        tx.send_replace(Some(value.clone()));
                    }
                    return value;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "rpc_pool_tests.rs"]
mod tests;
