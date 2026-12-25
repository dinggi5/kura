// 재시작 사이 롤백 감지 기준. 앱이 마지막으로 쓴 봉인을 디스크와 분리된 키체인 항목에 남긴다.
// 기준은 계정 0 키로 서명하고 장부 기준점을 인증하는 K_cp의 커밋먼트를 묶어, 다른 프로세스가 바꾸면 드러난다.
use super::model::{json_hash, SealSnapshot, SealV1};
use crate::{
    checkpoint_key,
    policy::{self, WalletOwner},
    secure_store::{self, StoreTier},
    store::data_dir,
    wallet::{
        self,
        protection::{WalletProtection, WALLET_VERSION_SEALED},
    },
};
use alloy::primitives::{FixedBytes, Signature, B256};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// 이전 판이 남긴 서명 없는 기준. 읽기 호환용으로만 남긴다.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct AnchorV1 {
    v: u8,
    wallet_id: FixedBytes<16>,
    seq: u64,
    digest: B256,
    min_wallet_version: u8,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct AnchorV2 {
    v: u8,
    owner: WalletOwner,
    #[serde(deserialize_with = "super::model::fixed")]
    wallet_id: FixedBytes<16>,
    seq: u64,
    #[serde(deserialize_with = "super::model::fixed")]
    digest: B256,
    min_wallet_version: u8,
    #[serde(deserialize_with = "super::model::fixed")]
    checkpoint_key_commit: B256,
    #[serde(deserialize_with = "super::model::fixed")]
    sig: FixedBytes<65>,
}

impl AnchorV2 {
    fn message(&self) -> [u8; 130] {
        let mut m = [0; 130];
        m[..20].copy_from_slice(b"Kura/seal-anchor/v2\0");
        m[20] = self.v;
        m[21..41].copy_from_slice(&self.owner.as_bytes20());
        m[41..57].copy_from_slice(self.wallet_id.as_slice());
        m[57..65].copy_from_slice(&self.seq.to_be_bytes());
        m[65..97].copy_from_slice(self.digest.as_slice());
        m[97] = self.min_wallet_version;
        m[98..].copy_from_slice(self.checkpoint_key_commit.as_slice());
        m
    }

    fn unsigned(record: &SealV1, commit: [u8; 32]) -> Self {
        Self {
            v: 2,
            owner: record.owner.clone(),
            wallet_id: record.wallet_id,
            seq: record.seq,
            digest: json_hash(record),
            min_wallet_version: WALLET_VERSION_SEALED,
            checkpoint_key_commit: commit.into(),
            sig: FixedBytes::ZERO,
        }
    }

    fn sign(record: &SealV1, commit: [u8; 32], root: &PrivateKeySigner) -> Result<Self, String> {
        if root.address().as_slice() != record.owner.as_bytes20() {
            return Err(super::invalid());
        }
        let mut anchor = Self::unsigned(record, commit);
        anchor.sig = root
            .sign_message_sync(&anchor.message())
            .map_err(|_| super::invalid())?
            .as_bytes()
            .into();
        if !anchor.verify(&record.owner) {
            return Err(super::invalid());
        }
        Ok(anchor)
    }

    fn verify(&self, owner: &WalletOwner) -> bool {
        if self.v != 2
            || self.owner != *owner
            || self.seq == 0
            || self.wallet_id.0 == [0; 16]
            || self.min_wallet_version < WALLET_VERSION_SEALED
            || self.checkpoint_key_commit == B256::ZERO
            || !matches!(self.sig[64], 27 | 28)
        {
            return false;
        }
        let Ok(sig) = Signature::from_raw(self.sig.as_slice()) else {
            return false;
        };
        sig.normalize_s().is_none()
            && sig
                .recover_address_from_msg(self.message())
                .is_ok_and(|a| a.into_array() == owner.as_bytes20())
    }
}

#[derive(Clone)]
enum Loaded {
    Absent,
    LegacyV1(AnchorV1),
    SignedV2(AnchorV2),
    /// 항목은 있지만 형식·서명이 맞지 않는다.
    Tampered,
    Failed(Instant),
}

// 키체인을 읽지 못하면 잠시 뒤 다시 읽는다. 매 확인마다 묻지 않아 반복 확인 창을 막는다.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Verdict {
    /// 기준과 같거나 더 새로운 봉인, 또는 기준이 필요 없는 상태.
    Fresh,
    /// 기준이 없거나 읽지 못했거나 위조됐고, 재승인이 필요하다.
    Unanchored,
    /// 기준보다 오래됐거나 갈라진 봉인, 또는 봉인 이전 지갑 형식으로 내려간 지갑.
    Rollback,
}

type Key = (PathBuf, WalletOwner);
// 키체인은 프로세스마다 한 번만 읽는다. 실행 중 변화는 메모리의 순번 감시가 맡는다.
static GEN: AtomicU64 = AtomicU64::new(0);
static CACHE: LazyLock<Mutex<HashMap<Key, (u64, Loaded)>>> = LazyLock::new(Default::default);

fn cache() -> std::sync::MutexGuard<'static, HashMap<Key, (u64, Loaded)>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

// 키체인은 사용자 단위라 지갑 폴더 대신 루트 주소로 항목을 나눈다.
pub(super) fn account(owner: &WalletOwner) -> String {
    format!("seal-anchor:{owner}")
}

fn parse(bytes: &[u8], owner: &WalletOwner) -> Loaded {
    if let Ok(a) = serde_json::from_slice::<AnchorV2>(bytes) {
        return if a.verify(owner) {
            Loaded::SignedV2(a)
        } else {
            Loaded::Tampered
        };
    }
    match serde_json::from_slice::<AnchorV1>(bytes) {
        Ok(a) if a.v == 1 && a.seq > 0 && a.wallet_id.0 != [0; 16] => Loaded::LegacyV1(a),
        _ => Loaded::Tampered,
    }
}

fn load(owner: &WalletOwner) -> Loaded {
    let Ok(dir) = data_dir() else {
        return Loaded::Failed(Instant::now());
    };
    let key = (dir, owner.clone());
    let started = {
        let all = cache();
        match all.get(&key) {
            Some((_, Loaded::Failed(at))) if at.elapsed() >= RETRY => {}
            Some((_, hit)) => return hit.clone(),
            None => {}
        }
        GEN.load(Ordering::SeqCst)
    };
    // 키체인 호출은 사용자 확인을 기다릴 수 있으므로 캐시 잠금 밖에서 한다.
    let loaded = match secure_store::get(&account(owner)) {
        Ok(None) => Loaded::Absent,
        Ok(Some(stored)) => {
            let loaded = parse(&stored.bytes, owner);
            // 서명된 기준만 보호 키체인으로 옮긴다. 서명 없는 v1은 위조와 구분할 수 없다.
            if matches!(loaded, Loaded::SignedV2(_))
                && secure_store::is_protected()
                && stored.tier == StoreTier::Legacy
            {
                let _ = secure_store::set_exclusive(&account(owner), &stored.bytes);
            }
            loaded
        }
        Err(_) => Loaded::Failed(Instant::now()),
    };
    // 읽는 사이 record가 넣은 새 기준을 오래된 읽기 결과로 덮지 않는다.
    let mut all = cache();
    match all.get(&key) {
        Some((g, hit)) if *g > started && !matches!(hit, Loaded::Failed(_)) => hit.clone(),
        _ => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            all.insert(key, (g, loaded.clone()));
            loaded
        }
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
            Loaded::SignedV2(a) if a.min_wallet_version < WALLET_VERSION_SEALED => Verdict::Fresh,
            Loaded::LegacyV1(a) if a.min_wallet_version < WALLET_VERSION_SEALED => Verdict::Fresh,
            Loaded::Absent => Verdict::Fresh,
            Loaded::SignedV2(_) | Loaded::LegacyV1(_) => Verdict::Rollback,
            // 구형 지갑은 업그레이드 때 검토를 거치게만 한다.
            Loaded::Tampered | Loaded::Failed(_) => Verdict::Unanchored,
        };
    };
    let Some(record) = record else {
        return Verdict::Fresh;
    };
    let behind = |id: [u8; 16], seq: u64, digest: B256| {
        id != wallet_id || record.seq < seq || (record.seq == seq && json_hash(record) != digest)
    };
    match loaded {
        Loaded::SignedV2(a) if behind(a.wallet_id.0, a.seq, a.digest) => Verdict::Rollback,
        Loaded::SignedV2(_) => Verdict::Fresh,
        Loaded::LegacyV1(a) if behind(a.wallet_id.0, a.seq, a.digest) => Verdict::Rollback,
        // 서명 없는 기준은 서명된 기준을 지우고 심은 것과 구분할 수 없어 자율 권한이 있으면 재승인을 받는다.
        Loaded::LegacyV1(_) if !autonomous(&record.snapshot) => Verdict::Fresh,
        Loaded::LegacyV1(_) => Verdict::Unanchored,
        // 위조된 기준은 자율 권한과 무관하게 조용히 넘기지 않는다.
        Loaded::Tampered => Verdict::Unanchored,
        Loaded::Absent | Loaded::Failed(_) if !autonomous(&record.snapshot) => Verdict::Fresh,
        Loaded::Absent | Loaded::Failed(_) => Verdict::Unanchored,
    }
}

/// 앱이 디스크에 쓴 봉인을 서명된 기준으로 남긴다. 실패하면 호출자가 쓰기 실패로 차단한다.
pub(super) fn record(record: &SealV1, root: &PrivateKeySigner) -> Result<(), String> {
    let dir = data_dir()?;
    // 캐시 잠금을 잡기 전에 이전 기준을 읽는다(읽기가 같은 잠금을 쓴다).
    let prev = load(&record.owner);
    let existing = match &prev {
        Loaded::SignedV2(old) if old.wallet_id == record.wallet_id => {
            Some(old.checkpoint_key_commit.0)
        }
        _ => None,
    };
    let (commit, key) = checkpoint_key::ensure_for_anchor(&record.owner, existing.as_ref())?;
    let anchor = AnchorV2::sign(record, commit, root)?;
    let bytes = serde_json::to_vec(&anchor).map_err(|_| super::invalid())?;
    let stored = secure_store::set_exclusive(&account(&record.owner), &bytes);
    // 서명된 기준을 키체인에 남긴 직후, 캐시를 v2로 전환하기 전에 v1 장부 기준점을 v2로 옮겨
    // 동시 조회 스레드가 v2 기준과 v1 장부 사이의 일시 불일치를 보지 않게 한다.
    // 기준이 없거나 위조된 상태에서 복구할 때는 v1 기준점을 옮기지 않아 심어 둔 기준점이 인증되지 않는다.
    if stored.is_ok() && matches!(prev, Loaded::LegacyV1(_)) {
        crate::integrity::migrate_legacy_heads(&record.owner, &commit, &key);
    }
    {
        let mut all = cache();
        let slot = (dir, record.owner.clone());
        // 쓰기 결과를 알 수 없으면 다음 확인에서 다시 읽는다.
        match &stored {
            Ok(()) => {
                let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
                all.insert(slot, (g, Loaded::SignedV2(anchor)));
            }
            Err(_) => {
                all.remove(&slot);
            }
        }
    }
    stored
}

/// 비밀번호로 검증한 봉인이 기준보다 새로우면 기준을 따라 올린다(이전 버전에서 넘어온 기록 포함).
/// 실패해도 다음 실행에서 같은 봉인을 다시 받아들이므로 결과를 무시한다.
pub(super) fn advance(record: &SealV1, root: &PrivateKeySigner) {
    let behind = match load(&record.owner) {
        Loaded::Absent | Loaded::LegacyV1(_) => true,
        Loaded::SignedV2(a) => a.wallet_id == record.wallet_id && a.seq < record.seq,
        Loaded::Tampered | Loaded::Failed(_) => false,
    };
    if behind {
        let _ = self::record(record, root);
    }
}

/// 장부 기준점을 어떤 형식으로 인증할지 정하는 근거.
pub(crate) enum AnchorAuth {
    /// 서명된 기준이 있다. 기준점은 K_cp로 인증한다.
    Signed { owner: WalletOwner, commit: [u8; 32] },
    /// 이전 판의 서명 없는 기준만 있다. 서명된 기준으로 올라갈 때까지 v1 기준점을 쓴다.
    // 소유자는 v1 경로에서 쓰지 않지만 판정 근거를 테스트에서 대조한다.
    #[allow(dead_code)]
    LegacyV1(WalletOwner),
    /// 봉인이 필요한 지갑인데 기준이 없거나 맞지 않는다.
    MissingOrInvalid,
    /// 지갑이 없거나 봉인 이전 형식이다.
    NoWallet,
    KeychainErr,
}

pub(crate) fn checkpoint_auth() -> AnchorAuth {
    let Ok(dir) = data_dir() else {
        return AnchorAuth::MissingOrInvalid;
    };
    if !policy::path_present(&dir.join("wallet.enc")) {
        return AnchorAuth::NoWallet;
    }
    let Ok(w) = wallet::read_encrypted() else {
        return AnchorAuth::MissingOrInvalid;
    };
    let wallet_id = match w.protection() {
        Ok(WalletProtection::Legacy) => return AnchorAuth::NoWallet,
        Ok(WalletProtection::Sealed { wallet_id }) => wallet_id,
        Err(_) => return AnchorAuth::MissingOrInvalid,
    };
    let Ok(owner) = wallet::identity::root_owner_from_encrypted(&w) else {
        return AnchorAuth::MissingOrInvalid;
    };
    match load(&owner) {
        Loaded::SignedV2(a) if a.wallet_id.0 == wallet_id => AnchorAuth::Signed {
            owner,
            commit: a.checkpoint_key_commit.0,
        },
        Loaded::LegacyV1(a) if a.wallet_id.0 == wallet_id => AnchorAuth::LegacyV1(owner),
        Loaded::SignedV2(_) | Loaded::LegacyV1(_) | Loaded::Absent | Loaded::Tampered => {
            AnchorAuth::MissingOrInvalid
        }
        Loaded::Failed(_) => AnchorAuth::KeychainErr,
    }
}

/// 사용자가 직접 «다시 확인»을 누를 때 현재 폴더의 실패 백오프만 지운다.
pub(crate) fn invalidate_failed_all() {
    let Ok(dir) = data_dir() else {
        return;
    };
    cache().retain(|(path, _), (_, v)| *path != dir || !matches!(v, Loaded::Failed(_)));
}

/// 테스트에서 앱 재시작을 흉내 낸다: 현재 폴더의 키체인 캐시를 비운다.
#[cfg(test)]
pub(super) fn forget_cache() {
    let dir = data_dir().unwrap();
    cache().retain(|(path, _), _| *path != dir);
}

/// 테스트에서 보안 저장소 상태가 바뀔 때 모든 기준 캐시를 비운다.
#[cfg(test)]
pub(super) fn forget_all() {
    cache().clear();
}

/// 테스트에서 키체인 항목이 지워진 상황을 만든다.
#[cfg(test)]
pub(super) fn erase(owner: &WalletOwner) {
    let dir = data_dir().unwrap();
    secure_store::delete(&account(owner)).unwrap();
    cache().remove(&(dir, owner.clone()));
}

/// 테스트에서 다른 키로 서명한 기준을 만든다.
#[cfg(test)]
pub(super) fn signed_by(record: &SealV1, commit: [u8; 32], signer: &PrivateKeySigner) -> Vec<u8> {
    let mut anchor = AnchorV2::unsigned(record, commit);
    anchor.sig = signer
        .sign_message_sync(&anchor.message())
        .unwrap()
        .as_bytes()
        .into();
    serde_json::to_vec(&anchor).unwrap()
}
