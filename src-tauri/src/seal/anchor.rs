// 재시작 사이 롤백 감지 기준. 앱이 마지막으로 쓴 봉인을 디스크와 분리된 키체인 항목에 남긴다.
use super::model::{json_hash, SealSnapshot, SealV1};
use crate::{
    policy::WalletOwner,
    secure_store,
    store::data_dir,
    wallet::protection::{WalletProtection, WALLET_VERSION_SEALED},
};
use alloy::primitives::{FixedBytes, B256};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Anchor {
    v: u8,
    wallet_id: FixedBytes<16>,
    seq: u64,
    digest: B256,
    min_wallet_version: u8,
}

#[derive(Clone)]
enum Loaded {
    Absent,
    Present(Anchor),
    Failed(Instant),
}

// 키체인을 읽지 못하면 잠시 뒤 다시 읽는다. 매 확인마다 묻지 않아 반복 확인 창을 막는다.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Verdict {
    /// 기준과 같거나 더 새로운 봉인, 또는 기준이 필요 없는 상태.
    Fresh,
    /// 기준이 없거나 읽지 못했고, 자율 결제 권한이 남아 있어 재승인이 필요하다.
    Unanchored,
    /// 기준보다 오래됐거나 갈라진 봉인, 또는 봉인 이전 지갑 형식으로 내려간 지갑.
    Rollback,
}

type Key = (PathBuf, WalletOwner);
// 키체인은 프로세스마다 한 번만 읽는다. 실행 중 변화는 메모리의 순번 감시가 맡는다.
static CACHE: LazyLock<Mutex<HashMap<Key, Loaded>>> = LazyLock::new(Default::default);

// 키체인은 사용자 단위라 지갑 폴더 대신 루트 주소로 항목을 나눈다.
fn account(owner: &WalletOwner) -> String {
    format!("seal-anchor:{owner}")
}

fn load(owner: &WalletOwner) -> Loaded {
    let Ok(dir) = data_dir() else {
        return Loaded::Failed(Instant::now());
    };
    let key = (dir, owner.clone());
    match CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        Some(Loaded::Failed(at)) if at.elapsed() >= RETRY => {}
        Some(hit) => return hit.clone(),
        None => {}
    }
    // 키체인 호출은 사용자 확인을 기다릴 수 있으므로 캐시 잠금 밖에서 한다.
    let loaded = match secure_store::get(&account(owner)) {
        Ok(None) => Loaded::Absent,
        Ok(Some(bytes)) => serde_json::from_slice::<Anchor>(&bytes)
            .ok()
            .filter(|a| a.v == 1)
            .map_or(Loaded::Failed(Instant::now()), Loaded::Present),
        Err(_) => Loaded::Failed(Instant::now()),
    };
    // 읽는 사이 record가 넣은 새 기준을 오래된 읽기 결과로 덮지 않는다.
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match cache.get(&key) {
        Some(Loaded::Failed(_)) | None => {
            cache.insert(key, loaded.clone());
            loaded
        }
        Some(hit) => hit.clone(),
    }
}

fn autonomous(snapshot: &SealSnapshot) -> bool {
    let limits = &snapshot.settings.limits_by_chain;
    limits.main.auto_approve_usdc != "0"
        || limits.test.auto_approve_usdc != "0"
        || limits.main.auto_daily_usdc.is_some()
        || limits.test.auto_daily_usdc.is_some()
        || !snapshot.settings.auto_trusted_only
        || !snapshot.trusted.main.is_empty()
        || !snapshot.trusted.test.is_empty()
        || snapshot.trusted_sellers.is_some()
        || snapshot.agents.as_ref().is_some_and(|a| !a.is_empty())
}

/// 서명이 확인된 봉인(`record`)을 기준과 대조한다. 서명 검증은 호출자가 먼저 끝낸다.
pub(super) fn verdict(
    owner: &WalletOwner,
    protection: WalletProtection,
    record: Option<&SealV1>,
) -> Verdict {
    let loaded = load(owner);
    let WalletProtection::Sealed { wallet_id } = protection else {
        return match loaded {
            Loaded::Present(a) if a.min_wallet_version < WALLET_VERSION_SEALED => Verdict::Fresh,
            Loaded::Absent => Verdict::Fresh,
            Loaded::Present(_) => Verdict::Rollback,
            // 구형 지갑은 업그레이드 때 검토를 거치게만 한다.
            Loaded::Failed(_) => Verdict::Unanchored,
        };
    };
    let Some(record) = record else {
        return Verdict::Fresh;
    };
    match loaded {
        Loaded::Present(a) => {
            let older =
                record.seq < a.seq || (record.seq == a.seq && json_hash(record) != a.digest);
            if a.wallet_id.0 != wallet_id || older {
                Verdict::Rollback
            } else {
                Verdict::Fresh
            }
        }
        Loaded::Absent | Loaded::Failed(_) if !autonomous(&record.snapshot) => Verdict::Fresh,
        Loaded::Absent | Loaded::Failed(_) => Verdict::Unanchored,
    }
}

/// 앱이 디스크에 쓴 봉인을 기준으로 남긴다. 실패하면 호출자가 쓰기 실패로 차단한다.
pub(super) fn record(record: &SealV1) -> Result<(), String> {
    let dir = data_dir()?;
    let anchor = Anchor {
        v: 1,
        wallet_id: record.wallet_id,
        seq: record.seq,
        digest: json_hash(record),
        min_wallet_version: WALLET_VERSION_SEALED,
    };
    let bytes = serde_json::to_vec(&anchor).map_err(|_| super::invalid())?;
    let key = (dir, record.owner.clone());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let stored = secure_store::set(&account(&record.owner), &bytes);
    // 쓰기 결과를 알 수 없으면 다음 확인에서 다시 읽는다.
    match &stored {
        Ok(()) => cache.insert(key, Loaded::Present(anchor)),
        Err(_) => cache.remove(&key),
    };
    stored
}

/// 비밀번호로 검증한 봉인이 기준보다 새로우면 기준을 따라 올린다(이전 버전에서 넘어온 기록 포함).
/// 실패해도 다음 실행에서 같은 봉인을 다시 받아들이므로 결과를 무시한다.
pub(super) fn advance(record: &SealV1) {
    let behind = match load(&record.owner) {
        Loaded::Absent => true,
        Loaded::Present(a) => a.wallet_id == record.wallet_id && a.seq < record.seq,
        Loaded::Failed(_) => false,
    };
    if behind {
        let _ = self::record(record);
    }
}

/// 테스트에서 앱 재시작을 흉내 낸다: 현재 폴더의 키체인 캐시를 비운다.
#[cfg(test)]
pub(super) fn forget_cache() {
    let dir = data_dir().unwrap();
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(path, _), _| *path != dir);
}

/// 테스트에서 키체인 항목이 지워진 상황을 만든다.
#[cfg(test)]
pub(super) fn erase(owner: &WalletOwner) {
    let dir = data_dir().unwrap();
    secure_store::delete(&account(owner)).unwrap();
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&(dir, owner.clone()));
}
