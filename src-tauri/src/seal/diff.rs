use super::{
    anchor::{self, Verdict},
    model::{json_hash, SealSnapshot, SealV1},
    snapshot::{Current, Disk},
    storage::{self, FileData},
    CHAINS, STALE,
};
use crate::{
    policy::WalletOwner,
    wallet::{self, protection::WalletProtection, EncryptedWallet},
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SealState {
    Uninitialized,
    Unverified,
    Ok,
    Changed,
    Missing,
    Invalid,
    Unreadable,
    Rollback,
    Unanchored,
    WriteFailed,
}

#[derive(Serialize)]
pub(crate) struct SealItem {
    pub field: String,
    pub chain_id: Option<u64>,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct SealCheck {
    pub state: SealState,
    pub blocked: bool,
    pub owner: Option<WalletOwner>,
    pub digest: Option<String>,
    pub items: Vec<SealItem>,
    pub can_restore: bool,
    pub can_accept: bool,
    pub can_reset: bool,
    pub reset_chain_id: u64,
}

impl SealCheck {
    pub(super) fn failed(state: SealState) -> Self {
        Self {
            state,
            blocked: true,
            owner: None,
            digest: None,
            items: vec![],
            can_restore: false,
            can_accept: false,
            can_reset: false,
            reset_chain_id: crate::policy::BASE_SEPOLIA_ID,
        }
    }
}

pub(super) fn reset_chain_id(record: Option<&SealV1>, current: Option<&Current>) -> u64 {
    record
        .map(|r| r.snapshot.settings.chain_id)
        .or_else(|| current.map(|c| c.snapshot.settings.chain_id))
        .filter(|id| CHAINS.contains(id))
        .unwrap_or(crate::policy::BASE_SEPOLIA_ID)
}

pub(crate) fn accounts_seal_verified(wallet: &EncryptedWallet) -> bool {
    if crate::finance::FINANCE_GATE.seal_blocked() {
        return false;
    }
    let _guard = storage::guard();
    let Ok(owner) = wallet::identity::root_owner_from_encrypted(wallet) else {
        return false;
    };
    let Ok(protection) = wallet.protection() else {
        return false;
    };
    let id = protection.id().ok();
    if storage::has_other_authenticated_wallet(id.map(|id| (&owner, id))).unwrap_or(true) {
        return false;
    }
    let Ok(disk) = Disk::read() else {
        return false;
    };
    let files = disk.files();
    if files
        .iter()
        .any(|f| matches!(f, FileData::Unreadable | FileData::Oversize(_)))
    {
        return false;
    }
    let Ok(current) = disk.current(&owner, protection == WalletProtection::Legacy) else {
        return false;
    };
    let Some(id) = id else {
        return matches!(disk.seal, FileData::Missing);
    };
    if files.iter().any(|f| matches!(f, FileData::Missing)) {
        return false;
    }
    let Ok(bytes) = disk.seal.bytes() else {
        return false;
    };
    let Ok(record) = SealV1::decode(bytes) else {
        return false;
    };
    if record.verify(&owner, id).is_err() || record.owner != owner || record.wallet_id.0 != id {
        return false;
    }
    if storage::is_rollback_readonly(&record).unwrap_or(true)
        || anchor::verdict(&owner, protection, Some(&record)) != Verdict::Fresh
    {
        return false;
    }
    let Ok(runtime) = storage::status(&owner, id, wallet.fingerprint()) else {
        return false;
    };
    matches!(runtime, SealState::Ok | SealState::Unverified) && current.snapshot == record.snapshot
}

pub(super) struct Review {
    pub wallet: EncryptedWallet,
    pub owner: WalletOwner,
    pub disk: Disk,
    pub record: Option<SealV1>,
    pub current: Option<Current>,
    pub check: SealCheck,
}

impl Review {
    pub fn expect(&self, digest: &str) -> Result<(), String> {
        if self.check.digest.as_deref() != Some(digest) {
            return Err(STALE.into());
        }
        Ok(())
    }

    // 호출자가 쓰기 잠금을 보유한다. 서명과 현재 정책은 독립적으로 검증한다.
    pub fn read() -> Result<Self, String> {
        Self::inspect().inspect_err(|_| {
            if storage::invalidate_other_wallets(None).is_err() {
                super::gate::notify(true);
            }
        })
    }

    fn inspect() -> Result<Self, String> {
        let wallet = wallet::read_encrypted()?;
        let owner = wallet::identity::root_owner_from_encrypted(&wallet)?;
        let protection = wallet.protection()?;
        let id = protection.id().ok();
        storage::invalidate_other_wallets(id.map(|id| (&owner, id)))?;
        let disk = Disk::read()?;
        let current = disk
            .current(&owner, protection == WalletProtection::Legacy)
            .ok();
        let signed = id.and_then(|id| {
            let record = SealV1::decode(disk.seal.bytes().ok()?).ok()?;
            record.verify(&owner, id).ok()?;
            Some(record)
        });
        let anchored = anchor::verdict(&owner, protection, signed.as_ref());
        let rollback = match &signed {
            Some(s) => !storage::observe(s)?,
            None => false,
        } || anchored == Verdict::Rollback;
        let unanchored = anchored == Verdict::Unanchored;
        let record = signed.filter(|_| !rollback);
        let snapshot = current.as_ref().map(|c| &c.snapshot);
        let baseline = record.as_ref().map(|r| &r.snapshot);
        let files = disk.files();
        // 등록부는 없어도 되는 파일이라 손상만 아래의 current 해석 실패(Invalid)로 드러난다.
        let state = if files.iter().any(|f| matches!(f, FileData::Unreadable)) {
            SealState::Unreadable
        } else if rollback {
            SealState::Rollback
        } else if files.iter().any(|f| matches!(f, FileData::Oversize(_))) {
            SealState::Invalid
        } else if let Some(id) = id {
            let runtime = storage::status(&owner, id, wallet.fingerprint())?;
            if matches!(runtime, SealState::WriteFailed | SealState::Uninitialized) {
                runtime
            } else if files.iter().any(|f| matches!(f, FileData::Missing)) {
                SealState::Missing
            } else if record.is_none() || current.is_none() {
                SealState::Invalid
            } else if snapshot != baseline {
                SealState::Changed
            } else if unanchored {
                SealState::Unanchored
            } else {
                runtime
            }
        } else if !matches!(disk.seal, FileData::Missing) {
            SealState::Invalid
        } else {
            SealState::Uninitialized
        };
        if let Some(id) = id {
            if !matches!(state, SealState::Ok | SealState::Unverified) {
                storage::block(&owner, id, state);
            }
        }
        let reset_chain = reset_chain_id(record.as_ref(), current.as_ref());
        // 손상 파일도 검토 중 교체되면 재확인한다. 원문과 RPC는 반환하지 않는다.
        let digest = json_hash((
            &owner,
            id,
            state,
            wallet.fingerprint(),
            &record,
            snapshot,
            files.map(FileData::evidence),
            disk.agents.evidence(),
            reset_chain,
        ));
        let check = SealCheck {
            state,
            blocked: state != SealState::Ok,
            owner: Some(owner.clone()),
            digest: Some(digest.to_string()),
            // 기준이 없으면 비교할 이전 값이 없으므로 현재 정책 전체를 보여 준다.
            items: items(
                baseline.filter(|_| state != SealState::Unanchored),
                snapshot,
            ),
            can_reset: !matches!(state, SealState::Unreadable),
            can_restore: record.is_some()
                && state != SealState::Unanchored
                && disk.can_write_trusted()
                && !matches!(state, SealState::Unreadable),
            can_accept: accept_limits_valid(state, current.as_ref())
                && !matches!(state, SealState::Unreadable),
            reset_chain_id: reset_chain,
        };
        Ok(Self {
            wallet,
            owner,
            disk,
            record,
            current,
            check,
        })
    }
}

/// 외부 변경 수용(`Accept`)은 두 체인 모두 현행 한도 불변식을 통과해야 한다.
/// 레거시 최초 봉인(`Uninitialized`)은 기존 자율 한도 조합 보존 계약을 유지한다.
fn accept_limits_valid(state: SealState, current: Option<&Current>) -> bool {
    let Some(current) = current else {
        return false;
    };
    let allow_legacy_auto = state == SealState::Uninitialized;
    CHAINS.into_iter().all(|id| {
        crate::settings::validate_chain_limits_with(
            id,
            &current.settings.limits_for(id),
            allow_legacy_auto,
        )
        .is_ok()
    })
}

fn items(before: Option<&SealSnapshot>, after: Option<&SealSnapshot>) -> Vec<SealItem> {
    let mut out = vec![];
    let mut push = |field: &str, chain_id, before: Option<String>, after: Option<String>| {
        if before != after {
            out.push(SealItem {
                field: field.to_owned(),
                chain_id,
                before,
                after,
            });
        }
    };
    macro_rules! field {
        ($name:ident) => {
            push(
                stringify!($name),
                None,
                before.map(|s| s.settings.$name.to_string()),
                after.map(|s| s.settings.$name.to_string()),
            )
        };
    }
    field!(chain_id);
    field!(rpc_hash);
    field!(auto_lock_mins);
    field!(lock_on_blur);
    field!(auto_trusted_only);
    field!(agent_lookup);
    field!(notify_auto);
    field!(notify_hide_amount);
    for id in CHAINS {
        let limits = |s: &SealSnapshot| s.settings.limits_by_chain.get(id).ok()?.display().ok();
        let a = before.and_then(limits);
        let b = after.and_then(limits);
        macro_rules! limit {
            ($name:ident) => {
                push(
                    stringify!($name),
                    Some(id),
                    a.as_ref().map(|x| x.$name.clone()),
                    b.as_ref().map(|x| x.$name.clone()),
                )
            };
        }
        limit!(single_usdc);
        limit!(daily_usdc);
        limit!(single_eth);
        limit!(daily_eth);
        limit!(auto_approve_usdc);
        limit!(auto_daily_usdc);
        seller_items(before, after, id, &mut push);
        let old = before
            .and_then(|s| s.trusted.get(id).ok())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let new = after
            .and_then(|s| s.trusted.get(id).ok())
            .map(Vec::as_slice)
            .unwrap_or_default();
        for addr in old.iter().filter(|a| new.binary_search(a).is_err()) {
            push("trusted", Some(id), Some(addr.clone()), None);
        }
        for addr in new.iter().filter(|a| old.binary_search(a).is_err()) {
            push("trusted", Some(id), None, Some(addr.clone()));
        }
    }
    agent_items(
        before.and_then(|s| s.agents.as_ref()),
        after.and_then(|s| s.agents.as_ref()),
        before.is_some() && after.is_some(),
        &mut push,
    );
    out
}

type Push<'a> = dyn FnMut(&str, Option<u64>, Option<String>, Option<String>) + 'a;

fn seller_items(
    before: Option<&SealSnapshot>,
    after: Option<&SealSnapshot>,
    id: u64,
    push: &mut Push<'_>,
) {
    let old = before.map_or(&[][..], |s| s.sellers_on(id));
    let new = after.map_or(&[][..], |s| s.sellers_on(id));
    let show = |s: &crate::policy::TrustedSeller| format!("{} · {}", s.origin, s.pay_to);
    for s in old.iter().filter(|s| new.binary_search(s).is_err()) {
        push("trusted_seller", Some(id), Some(show(s)), None);
    }
    for s in new.iter().filter(|s| old.binary_search(s).is_err()) {
        push("trusted_seller", Some(id), None, Some(show(s)));
    }
}

fn agent_items(
    before: Option<&super::registry::Registry>,
    after: Option<&super::registry::Registry>,
    both: bool,
    push: &mut Push<'_>,
) {
    if both && before.is_some() != after.is_some() {
        let on = |r: Option<&super::registry::Registry>| r.map(|_| "true".to_owned());
        push("agents", None, on(before), on(after));
    }
    let empty = Default::default();
    let (old, new) = (before.unwrap_or(&empty), after.unwrap_or(&empty));
    let ids: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for id in ids {
        let (a, b) = (old.get(id), new.get(id));
        let address =
            |x: Option<&crate::policy::RegisteredAgent>| x.map(|x| format!("{id} {}", x.address));
        push("agent", None, address(a), address(b));
        for chain in CHAINS {
            let head = |x: Option<&crate::policy::RegisteredAgent>| {
                let head = x?.mandate_heads.get(&chain)?;
                Some(format!("{id} {}", &head[..head.len().min(12)]))
            };
            push("mandate", Some(chain), head(a), head(b));
        }
    }
}
