// 검사 범위는 디렉터리 검색 결과가 아니라 현재 지갑에 등록된 계정으로 정한다.
use super::archive::{
    archive_tail_checked, read_archive_checked, read_history_checked, HistoryRead,
};
use super::repeat::{archive_covers_window, recent_for_chain, set_aside_recently};
use super::{history_guard, HistoryEntry};
use crate::policy::{self, Account, WalletOwner, REPEAT_WINDOW_SECS};
use crate::{chain, store, wallet};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GuardScope {
    pub chain_id: u64,
    pub root_owner: WalletOwner,
    pub account: u32,
    pub sender: WalletOwner,
}

impl GuardScope {
    pub(crate) fn active() -> Result<Self, String> {
        let active = wallet::active_account()?;
        let scope = Self {
            chain_id: chain::active_chain().chain_id,
            root_owner: wallet::identity::current_root_owner()?,
            account: active.index,
            sender: WalletOwner::parse(&active.address)?,
        };
        scope.accounts()?;
        Ok(scope)
    }

    fn accounts(&self) -> Result<(Vec<Account>, bool), String> {
        let wallet = wallet::read_encrypted()?;
        let accounts = wallet.accounts();
        if chain::chain_by_id(self.chain_id).is_none()
            || wallet::identity::root_owner_from_encrypted(&wallet)? != self.root_owner
            || !accounts.iter().any(|a| {
                a.index == self.account
                    && a.address.trim().eq_ignore_ascii_case(self.sender.as_str())
            })
        {
            return Err("REVIEW_CHANGED".into());
        }
        Ok((accounts, wallet.accounts_verified()))
    }

    fn path(&self) -> Result<PathBuf, ()> {
        chain::chain_by_id(self.chain_id).ok_or(())?;
        let base = policy::chain_file_name(self.chain_id, "history");
        Ok(store::data_dir()
            .map_err(|_| ())?
            .join(policy::account_file_name(&base, self.account)))
    }

    fn owns(&self, e: &HistoryEntry) -> bool {
        // 구기록만 한쪽 소유자 필드로 식별한다. 대상 정보가 있는 신규 서명에는 두 값 모두 필요하다.
        if (!e.origin.is_empty() || !e.target_hash.is_empty())
            && (e.from.is_empty() || e.spend_owner.is_none())
        {
            return false;
        }
        policy::history_strictly_owned_by(e, self.sender.as_str(), self.root_owner.as_str())
    }
}

pub(super) fn read_disk(hot: &Path, now: u64, full: bool) -> Result<Vec<HistoryEntry>, ()> {
    let mut list = match read_history_checked(hot) {
        HistoryRead::Loaded(list) => list,
        HistoryRead::Missing => Vec::new(),
        HistoryRead::Unreadable => return Err(()),
    };
    if set_aside_recently(hot, now, REPEAT_WINDOW_SECS) {
        return Err(());
    }
    let archive = policy::history_archive_path(hot);
    let rows = if full {
        read_archive_checked(&archive).map_err(|_| ())?
    } else {
        let (tail, whole) = archive_tail_checked(&archive)?;
        if !archive_covers_window(&tail, whole, now, REPEAT_WINDOW_SECS) {
            return Err(());
        }
        tail
    };
    list.extend(rows.into_iter().rev());
    Ok(list)
}

// 디스크 결말이 메모리보다 우선한다. 충돌하는 디스크 사본은 체인 확인으로만 확정한다.
pub(super) fn merge(
    scope: &GuardScope,
    disk: Vec<HistoryEntry>,
    memory: &[HistoryEntry],
) -> Result<Vec<HistoryEntry>, ()> {
    let mut by_id = HashMap::<String, usize>::new();
    let mut rows = Vec::<HistoryEntry>::new();
    for e in disk.into_iter().filter(|e| scope.owns(e)) {
        if !e.id.is_empty() {
            if let Some(&index) = by_id.get(&e.id) {
                let prev = &mut rows[index];
                if prev.ts != e.ts
                    || prev.token != e.token
                    || prev.token_address != e.token_address
                    || prev.amount != e.amount
                    || !prev.to.eq_ignore_ascii_case(&e.to)
                    || prev.origin != e.origin
                    || prev.target_hash != e.target_hash
                    || prev.vault_action != e.vault_action
                    || prev.vault_address != e.vault_address
                    || (prev.status != e.status && prev.checked == e.checked)
                {
                    return Err(());
                }
                if e.checked {
                    *prev = e;
                }
                continue;
            }
            by_id.insert(e.id.clone(), rows.len());
        }
        rows.push(e);
    }
    for e in memory
        .iter()
        .rev()
        .filter(|e| !e.from.is_empty() && scope.owns(e))
    {
        if e.id.is_empty() || by_id.insert(e.id.clone(), rows.len()).is_none() {
            rows.push(e.clone());
        }
    }
    rows.retain(|e| policy::is_active_payment_status(&e.status));
    rows.sort_by_key(|e| std::cmp::Reverse(e.ts));
    Ok(rows)
}

fn load(scope: &GuardScope, now: u64, full: bool) -> Result<Vec<HistoryEntry>, ()> {
    let hot = scope.path()?;
    let (disk, memory) = {
        let _guard = history_guard();
        (
            read_disk(&hot, now, full)?,
            recent_for_chain(scope.chain_id),
        )
    };
    merge(scope, disk, &memory)
}

pub(super) fn window(scope: &GuardScope, now: u64) -> Result<Vec<HistoryEntry>, ()> {
    let mut rows = load(scope, now, false)?;
    rows.retain(|e| super::guard::in_window(e.ts, now, REPEAT_WINDOW_SECS));
    Ok(rows)
}

/// 한 계정을 읽지 못해도 다른 계정의 유사 주소와 판매자 이력은 유지한다.
#[derive(Default)]
pub(crate) struct OwnerHistory {
    pub accounts: Vec<Account>,
    pub accounts_verified: bool,
    pub rows: Vec<Vec<HistoryEntry>>,
    pub owner_error: bool,
    pub history_error: bool,
}

impl OwnerHistory {
    pub fn read(scope: &GuardScope, now: u64) -> Self {
        let mut result = Self::default();
        let Ok((accounts, verified)) = scope.accounts() else {
            result.owner_error = true;
            return result;
        };
        result.accounts_verified = verified;
        for account in accounts {
            let Ok(sender) = WalletOwner::parse(&account.address) else {
                result.owner_error = true;
                continue;
            };
            let sub = GuardScope {
                account: account.index,
                sender,
                ..scope.clone()
            };
            result.accounts.push(account);
            match load(&sub, now, true) {
                Ok(rows) => result.rows.push(rows),
                Err(()) => result.history_error = true,
            }
        }
        result
    }

    /// 결제 ID를 주소마다 하나씩 남겨 표시할 주소를 자르기 전에 전체 집합을 대조한다.
    pub fn known_pay_tos(&self, origin: &str) -> Result<BTreeMap<String, String>, ()> {
        if !super::guard::is_normalized_origin(origin) {
            return Err(());
        }
        let mut known = BTreeMap::new();
        for e in self
            .rows
            .iter()
            .flatten()
            .filter(|e| is_payment(e) && e.origin == origin)
        {
            let to = policy::normalize_evm_address(&e.to).map_err(|_| ())?;
            known.entry(to).or_insert_with(|| e.id.clone());
        }
        Ok(known)
    }
}

pub(crate) fn is_payment(e: &HistoryEntry) -> bool {
    matches!(e.status.as_str(), "signed" | "settled" | "settle_failed")
}

/// 독립 조회에서는 일부 계정만 읽은 결과를 허용 목록으로 반환하지 않는다.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn known_pay_tos(scope: &GuardScope, origin: &str) -> Result<Vec<String>, ()> {
    let history = OwnerHistory::read(scope, store::now_secs());
    if history.owner_error || history.history_error {
        return Err(());
    }
    Ok(history.known_pay_tos(origin)?.into_keys().collect())
}
