// 재시작 사이 롤백 감지 기준. 앱이 마지막으로 쓴 봉인을 디스크와 분리된 키체인 항목에 남긴다.
// 기준은 계정 0 키로 서명하고 장부 기준점을 인증하는 K_cp의 커밋먼트를 묶어, 다른 프로세스가 바꾸면 드러난다.
use super::anchor_codec::{AnchorV1, AnchorV2};
use super::model::{json_hash, SealSnapshot, SealV1};
use crate::{
    checkpoint_key::{self, KeyState},
    policy::{self, WalletOwner},
    secure_store::{self, StoreTier},
    store::data_dir,
    wallet::{
        self,
        protection::{WalletProtection, WALLET_VERSION_SEALED},
    },
};
use alloy::primitives::B256;
use alloy::signers::local::PrivateKeySigner;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone)]
enum Loaded {
    Absent,
    LegacyV1(AnchorV1),
    SignedV2(AnchorV2),
    /// 항목은 있지만 형식·서명이 맞지 않는다.
    Tampered,
    /// `from_write == true`는 쓰기 실패로 세대를 올린 표지라 진행 중이던 오래된 읽기가 덮지 못한다.
    Failed { at: Instant, from_write: bool },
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

fn read_store(owner: &WalletOwner) -> Loaded {
    match secure_store::get(&account(owner)) {
        Ok(None) => Loaded::Absent,
        Ok(Some(stored)) => {
            let loaded = parse(&stored.bytes, owner);
            // 서명된 기준만 보호 키체인으로 옮긴다. 서명 없는 v1은 위조와 구분할 수 없다.
            if matches!(loaded, Loaded::SignedV2(_))
                && secure_store::is_protected()
                && stored.tier == StoreTier::Legacy
            {
                let _ = secure_store::set(&account(owner), &stored.bytes);
            }
            loaded
        }
        Err(_) => Loaded::Failed {
            at: Instant::now(),
            from_write: false,
        },
    }
}

fn load(owner: &WalletOwner) -> Loaded {
    let Ok(dir) = data_dir() else {
        return Loaded::Failed {
            at: Instant::now(),
            from_write: false,
        };
    };
    let key = (dir, owner.clone());
    let started = {
        let all = cache();
        match all.get(&key) {
            Some((_, Loaded::Failed { at, .. })) if at.elapsed() >= RETRY => {}
            Some((_, hit)) => return hit.clone(),
            None => {}
        }
        GEN.load(Ordering::SeqCst)
    };
    // 키체인 호출은 사용자 확인을 기다릴 수 있으므로 캐시 잠금 밖에서 한다.
    let loaded = read_store(owner);
    // 읽는 사이 record가 넣은 새 기준(또는 쓰기 실패 표지)을 오래된 읽기 결과로 덮지 않는다.
    let mut all = cache();
    match all.get(&key) {
        Some((g, hit))
            if *g > started
                && !matches!(hit, Loaded::Failed { from_write: false, .. }) =>
        {
            hit.clone()
        }
        _ => {
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            all.insert(key, (g, loaded.clone()));
            loaded
        }
    }
}

/// 쓰기 직전 전용 조회. 실패 백오프를 무시하고 키체인을 직접 다시 읽어 일시 오류 뒤 K_cp 파괴 회전을 막는다.
fn load_fresh(owner: &WalletOwner) -> Result<Loaded, String> {
    let loaded = read_store(owner);
    if matches!(loaded, Loaded::Failed { .. }) {
        return Err(crate::integrity::unavailable());
    }
    Ok(loaded)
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
            Loaded::Tampered | Loaded::Failed { .. } => Verdict::Unanchored,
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
        // K_cp가 사라졌거나 커밋먼트와 어긋나면 재승인 화면으로 유도해 새 K_cp·기준을 다시 세우게 한다.
        Loaded::SignedV2(a) => match checkpoint_key::load_verified(owner, &a.checkpoint_key_commit.0)
        {
            Ok(KeyState::Valid(_)) => Verdict::Fresh,
            Ok(KeyState::Missing | KeyState::Mismatch) => Verdict::Unanchored,
            Err(_) if !autonomous(&record.snapshot) => Verdict::Fresh,
            Err(_) => Verdict::Unanchored,
        },
        Loaded::LegacyV1(a) if behind(a.wallet_id.0, a.seq, a.digest) => Verdict::Rollback,
        // 서명 없는 기준은 서명된 기준을 지우고 심은 것과 구분할 수 없어 자율 권한이 있으면 재승인을 받는다.
        Loaded::LegacyV1(_) if !autonomous(&record.snapshot) => Verdict::Fresh,
        Loaded::LegacyV1(_) => Verdict::Unanchored,
        // 위조된 기준은 자율 권한과 무관하게 조용히 넘기지 않는다.
        Loaded::Tampered => Verdict::Unanchored,
        Loaded::Absent | Loaded::Failed { .. } if !autonomous(&record.snapshot) => Verdict::Fresh,
        Loaded::Absent | Loaded::Failed { .. } => Verdict::Unanchored,
    }
}

/// 앱이 디스크에 쓴 봉인을 서명된 기준으로 남긴다. 실패하면 호출자가 쓰기 실패로 차단한다.
pub(super) fn record(
    record: &SealV1,
    root: &PrivateKeySigner,
    from_legacy_wallet: bool,
) -> Result<(), String> {
    let dir = data_dir()?;
    // 캐시 백오프를 우회해 현재 키체인 상태를 직접 읽는다(일시 오류 뒤 기존 K_cp 덮어쓰기 방지).
    let prev = load_fresh(&record.owner)?;
    let prev_v2_key = match &prev {
        Loaded::SignedV2(old) => {
            // 키체인 접근 오류는 키 부재로 오인해 기존 K_cp를 덮어쓰지 않고 즉시 실패한다.
            match checkpoint_key::load_verified_fresh(&record.owner, &old.checkpoint_key_commit.0)?
            {
                KeyState::Valid(k) => Some((old.wallet_id, old.checkpoint_key_commit.0, k)),
                KeyState::Missing | KeyState::Mismatch => None,
            }
        }
        _ => None,
    };
    let reuse_commit = prev_v2_key
        .as_ref()
        .filter(|(id, _, _)| *id == record.wallet_id)
        .map(|(_, c, _)| *c);
    let (commit, key) = checkpoint_key::ensure_for_anchor(&record.owner, reuse_commit.as_ref())?;
    let anchor = AnchorV2::sign(record, commit, root)?;
    let bytes = serde_json::to_vec(&anchor).map_err(|_| super::invalid())?;
    let stored = secure_store::set(&account(&record.owner), &bytes);
    let should_migrate = matches!(prev, Loaded::LegacyV1(_))
        || (from_legacy_wallet && matches!(prev, Loaded::Absent));
    let slot = (dir, record.owner.clone());
    match &stored {
        Ok(()) => {
            if should_migrate {
                // 기준 캐시 전환과 v1 장부 이관을 한 배타 구간으로 묶어 동시 쓰기와 경합을 막는다.
                crate::integrity::with_transition_lock(|| {
                    crate::integrity::migrate_legacy_heads(&record.owner, &commit, &key);
                    let mut all = cache();
                    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
                    all.insert(slot, (g, Loaded::SignedV2(anchor)));
                });
            } else {
                let mut all = cache();
                let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
                all.insert(slot, (g, Loaded::SignedV2(anchor)));
            }
        }
        Err(_) => {
            // 새 K_cp를 덮어쓴 뒤 기준 저장에 실패하면 이전 유효 K_cp를 되돌려 분할 상태를 막는다.
            if let Some((_, old_commit, old_key)) = &prev_v2_key {
                if *old_commit != commit {
                    checkpoint_key::restore_for_anchor(&record.owner, old_key);
                }
            }
            // 세대를 올려 진행 중이던 오래된 읽기가 이전 기준을 다시 캐시하지 못하게 한다.
            let mut all = cache();
            let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
            all.insert(
                slot,
                (
                    g,
                    Loaded::Failed {
                        at: Instant::now(),
                        from_write: true,
                    },
                ),
            );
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
        Loaded::Tampered | Loaded::Failed { .. } => false,
    };
    if behind {
        let _ = self::record(record, root, false);
    }
}

/// 장부 기준점을 어떤 형식으로 인증할지 정하는 근거.
pub(crate) enum AnchorAuth {
    /// 서명된 기준이 있다. 기준점은 K_cp로 인증한다.
    Signed { owner: WalletOwner, commit: [u8; 32] },
    /// 이전 판의 서명 없는 기준만 있다. 서명된 기준으로 올라갈 때까지 v1 기준점을 쓴다.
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
        Loaded::Failed { .. } => AnchorAuth::KeychainErr,
    }
}

/// 사용자가 직접 «다시 확인» 또는 복구 승인을 누를 때 현재 폴더의 실패 백오프만 지운다.
pub(crate) fn invalidate_failed_all() {
    let Ok(dir) = data_dir() else {
        return;
    };
    cache().retain(|(path, _), (_, v)| *path != dir || !matches!(v, Loaded::Failed { .. }));
}

/// 테스트에서 앱 재시작을 흉내 낸다: 현재 폴더의 키체인 캐시만 비운다.
#[cfg(test)]
pub(super) fn forget_cache() {
    if let Ok(dir) = data_dir() {
        forget_dir(&dir);
    }
}

/// 테스트 폴더 정리 시 해당 폴더의 봉인 기준 캐시만 제거한다.
#[cfg(test)]
pub(super) fn forget_dir(dir: &std::path::Path) {
    cache().retain(|(path, _), _| path != dir);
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
    use alloy::signers::SignerSync;
    let mut anchor = AnchorV2::unsigned(record, commit);
    anchor.sig = signer
        .sign_message_sync(&anchor.message())
        .unwrap()
        .as_bytes()
        .into();
    serde_json::to_vec(&anchor).unwrap()
}
