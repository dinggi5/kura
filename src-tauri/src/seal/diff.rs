use super::{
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
        }
    }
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
        let rollback = match &signed {
            Some(s) => !storage::observe(s)?,
            None => false,
        };
        let record = signed.filter(|_| !rollback);
        let snapshot = current.as_ref().map(|c| &c.snapshot);
        let baseline = record.as_ref().map(|r| &r.snapshot);
        let files = disk.files();
        let state = if disk.agents {
            SealState::Invalid
        } else if files.iter().any(|f| matches!(f, FileData::Unreadable)) {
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
            } else {
                runtime
            }
        } else {
            SealState::Uninitialized
        };
        if let Some(id) = id {
            if !matches!(state, SealState::Ok | SealState::Unverified) {
                storage::block(&owner, id, state);
            }
        }
        // 손상 파일도 검토 중 교체되면 재확인한다. 원문과 RPC는 반환하지 않는다.
        let digest = json_hash((
            &owner,
            id,
            state,
            wallet.fingerprint(),
            &record,
            snapshot,
            files.map(FileData::evidence),
            disk.agents,
        ));
        let check = SealCheck {
            state,
            blocked: state != SealState::Ok,
            owner: Some(owner.clone()),
            digest: Some(digest.to_string()),
            items: items(baseline, snapshot),
            can_reset: !disk.agents && !matches!(state, SealState::Unreadable),
            can_restore: record.is_some()
                && !disk.agents
                && disk.can_write_trusted()
                && !matches!(state, SealState::Unreadable),
            can_accept: current.is_some() && !matches!(state, SealState::Unreadable),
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
    out
}
