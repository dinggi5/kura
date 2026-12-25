// 사용액 장부 복구 — 시계 역전은 기록 날짜를 오늘로 당기고, 손상은 파일을 옆에 보관한 뒤 새로 시작한다.
// 결말을 모르는 위임장 예약은 사람이 내역을 확인한 뒤 비밀번호로 풀 수 있다.

use super::ledger::{add_to, decimal, Charge, OwnerAgentSpend, Usage, STATE_RESERVED};
use super::reconcile::STALE_RESERVED_SECS;
use super::{
    commit, damaged, latest_day, ledger_guard, ledger_path, parse_format, read_raw,
    read_raw_checked, serialize, update, validate, AgentSpendFile, Clock, RawError,
};
use crate::i18n::ts;
use crate::integrity::WriteErr;
use crate::seal::NEEDS_UNLOCK;
use crate::store::{write_atomic_durable, DurableError};
use alloy::primitives::U256;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Health {
    Ok,
    /// 마지막 기록이 기기 시계의 오늘보다 늦다.
    Clock,
    /// 읽거나 해석하지 못했거나 기준점과 어긋난다.
    Damaged,
    /// macOS 키체인에 접근하지 못해 기준점을 확인할 수 없다.
    Keychain,
}

pub(crate) fn health_at(path: &Path, today: u64) -> Health {
    match read_raw_checked(path) {
        Ok(None) => Health::Ok,
        Ok(Some(raw)) => match parse_format(&raw) {
            Ok(file) if latest_day(&file) > today => Health::Clock,
            Ok(_) => Health::Ok,
            Err(_) => Health::Damaged,
        },
        Err(RawError::Keychain(_)) => Health::Keychain,
        Err(RawError::Damaged) => Health::Damaged,
    }
}

fn pull_charges(charges: &mut BTreeMap<String, Charge>, clock: Clock) {
    for c in charges.values_mut() {
        c.day = c.day.min(clock.today);
        c.at = c.at.min(clock.now);
    }
}

/// 오늘보다 늦은 날짜와 지금보다 늦은 시각을 오늘·지금으로 당긴다. 금액은 그대로 남는다.
pub(crate) fn pull_to(file: &mut AgentSpendFile, clock: Clock) -> Result<(), String> {
    for o in file.by_owner.values_mut() {
        for u in o.mandates.values_mut() {
            let later = u.by_day.split_off(&clock.today.saturating_add(1));
            for v in later.values() {
                add_to(
                    u.by_day.entry(clock.today).or_insert_with(|| "0".into()),
                    decimal(v)?,
                )?;
            }
            pull_charges(&mut u.charges, clock);
        }
        for p in o.projects.values_mut() {
            p.opened_at = p.opened_at.min(clock.now);
            p.last_active = p.last_active.min(clock.now);
            pull_charges(&mut p.charges, clock);
        }
    }
    Ok(())
}

/// 잠금 안에서 날짜를 당겨 쓴다. 손상된 장부는 건드리지 않는다.
pub(crate) fn pull_locked(path: &PathBuf, clock: Clock) -> Result<(), String> {
    let Some(raw) = read_raw(path)? else {
        return Ok(());
    };
    let mut file = parse_format(&raw)?;
    pull_to(&mut file, clock)?;
    validate(&file, clock.today)?;
    let after = serialize(&file)?;
    if after == raw {
        return Ok(());
    }
    commit(path, Some(&raw), &after)
}

/// 잠금 안에서 다시 확인해 손상일 때만 옆에 보관하고 기준점을 지운다. 키체인 삭제에 실패하면 원본을 되돌린다.
#[cfg(test)]
pub(crate) fn quarantine_locked(path: &Path, clock: Clock) -> Result<bool, String> {
    if health_at(path, clock.today) != Health::Damaged {
        return Ok(false);
    }
    // 깨진 심볼릭 링크도 격리 대상에 포함하고, 키체인 기준점 삭제에 실패하면 원본 파일을 원상 복구한다.
    let had_entry = std::fs::symlink_metadata(path).is_ok();
    let to = path.with_extension(format!("json.broken.{}", clock.now));
    if had_entry {
        std::fs::rename(path, &to).map_err(|_| damaged())?;
    }
    if let Err(e) = crate::integrity::forget(path) {
        if had_entry {
            let _ = std::fs::rename(&to, path);
        }
        return Err(e);
    }
    Ok(true)
}

/// 손상 장부를 옆에 보관하면서 내역에서 다시 센 사용액을 기준점 삭제 없이 원자적으로 교체한다.
/// 쓰기에 실패하면 기존 손상 파일과 기준점을 그대로 복원해 0으로 열리지 않게 한다.
pub(crate) fn replace_rebuilt_locked(
    path: &PathBuf,
    owner: &crate::policy::WalletOwner,
    usage: BTreeMap<String, Usage>,
    clock: Clock,
) -> Result<bool, String> {
    if health_at(path, clock.today) != Health::Damaged {
        return Ok(false);
    }
    let mut file = AgentSpendFile::default();
    file.by_owner.insert(
        owner.to_string(),
        OwnerAgentSpend {
            mandates: usage,
            projects: BTreeMap::new(),
        },
    );
    validate(&file, clock.today)?;
    let after = serialize(&file)?;
    let had_entry = std::fs::symlink_metadata(path).is_ok();
    let to = path.with_extension(format!("json.broken.{}", clock.now));
    if had_entry {
        std::fs::rename(path, &to).map_err(|_| damaged())?;
    }
    let res = crate::integrity::commit_replace(
        path,
        after.as_bytes(),
        || match write_atomic_durable(path, after.as_bytes()) {
            Ok(()) => Ok(()),
            Err(DurableError::NotWritten(e)) => Err(WriteErr::NotWritten(e)),
            Err(DurableError::NotDurable(e)) => {
                let _ = std::fs::remove_file(path);
                Err(WriteErr::Uncertain(e))
            }
        },
        |e| e,
    );
    if let Err(e) = res {
        if had_entry {
            let _ = std::fs::rename(&to, path);
        }
        return Err(e);
    }
    Ok(true)
}

fn refill_failed() -> String {
    ts!(
        "장부는 새로 시작했지만 거래 내역을 읽지 못해 AI 예산 사용액을 0부터 다시 셉니다.",
        "The ledger started over, but transaction history couldn't be read, so AI budgets are counting from 0."
    )
    .into()
}

/// 예약 뒤 정리 시간이 지나도 결말을 모르는 건.
fn stuck(c: &Charge, now: u64) -> bool {
    c.state == STATE_RESERVED && now.saturating_sub(c.at) > STALE_RESERVED_SECS
}

impl Usage {
    /// 결말을 모르는 예약의 합계(최소 단위).
    pub(crate) fn unresolved(&self, now: u64) -> Result<U256, String> {
        self.charges
            .values()
            .filter(|c| stuck(c, now))
            .try_fold(U256::ZERO, |acc, c| {
                acc.checked_add(decimal(&c.amount)?).ok_or_else(damaged)
            })
    }
}

impl OwnerAgentSpend {
    /// 이 줄기의 결말 모름 예약을 모두 돌려준다(같은 요청의 프로젝트 예약도 함께). 돌려줬으면 true.
    pub(crate) fn release_unresolved(&mut self, stem: &str, now: u64) -> Result<bool, String> {
        let ids: Vec<String> = self
            .mandates
            .get(stem)
            .map(|u| {
                u.charges
                    .iter()
                    .filter(|(_, c)| stuck(c, now))
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut any = false;
        for id in ids {
            any |= self.refund(&id)?;
        }
        Ok(any)
    }
}

/// 비밀번호를 받아 지갑 주인인지 확인한다. 없으면 화면이 비밀번호를 묻도록 `SEAL_NEEDS_UNLOCK`.
/// 봉인 지갑은 정책 검증까지 함께 통과시켜 누락된 비자율 봉인 기준을 승격한다.
/// 키 유도가 무거워 실행 스레드를 붙잡지 않게 따로 돌린다.
async fn require_password(password: Option<String>) -> Result<(), String> {
    let password = password.map(Zeroizing::new).ok_or(NEEDS_UNLOCK)?;
    tokio::task::spawn_blocking(move || {
        let keys = crate::wallet::unlock_verified(&password)?;
        if matches!(
            keys.protection,
            crate::wallet::protection::WalletProtection::Sealed { .. }
        ) {
            crate::seal::gate::VerifiedPolicy::verify(&keys)
                .map_err(|_| crate::seal::gate::BLOCKED.to_string())?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn amount_changed() -> String {
    ts!(
        "그 사이 확인하지 못한 결제 금액이 바뀌었습니다. 내역을 다시 확인해 주십시오.",
        "The unconfirmed amount changed meanwhile. Check the history again."
    )
    .into()
}

#[tauri::command]
pub(crate) fn agent_spend_health(force: Option<bool>) -> Result<Health, String> {
    let _g = ledger_guard();
    let path = ledger_path(crate::chain::active_chain().chain_id)?;
    if force.unwrap_or(false) {
        crate::integrity::invalidate_failed(&path);
    }
    Ok(health_at(&path, Clock::now().today))
}

/// 시계 역전은 비밀번호 없이 날짜만 당긴다. 손상은 장부를 보관하고 내역으로 사용액을 다시 세며 비밀번호가 필요하다.
/// 장부는 열렸으나 내역 재집계만 실패한 경우 화면에 유지할 안내 문구(`Some(notice)`)를 돌려준다.
#[tauri::command]
pub(crate) async fn repair_agent_spend(password: Option<String>) -> Result<Option<String>, String> {
    let chain_id = crate::chain::active_chain().chain_id;
    let path = ledger_path(chain_id)?;
    let clock = Clock::now();
    let state = {
        let _g = ledger_guard();
        health_at(&path, clock.today)
    };
    match state {
        Health::Ok => Ok(None),
        Health::Keychain => Err(crate::integrity::unavailable()),
        Health::Clock => {
            let _g = ledger_guard();
            pull_locked(&path, clock)?;
            Ok(None)
        }
        Health::Damaged => {
            require_password(password).await?;
            let _g = ledger_guard();
            match health_at(&path, clock.today) {
                Health::Ok | Health::Clock => return Ok(None),
                Health::Keychain => return Err(crate::integrity::unavailable()),
                Health::Damaged => {}
            }
            let owner = crate::wallet::identity::current_root_owner()?;
            let members = crate::agents::stem_members(chain_id, &owner)?;
            let rebuilt =
                super::rebuild::from_history_with_members(chain_id, &owner, &members, clock);
            match rebuilt {
                Ok(usage) if !usage.is_empty() => {
                    if replace_rebuilt_locked(&path, &owner, usage, clock)? {
                        crate::session::clear();
                    }
                    Ok(None)
                }
                Ok(_) => {
                    // 빈 장부도 보호 키체인 기준점과 함께 고정해 로그인 키체인 폴백 노출을 닫는다.
                    if replace_rebuilt_locked(&path, &owner, BTreeMap::new(), clock)? {
                        crate::session::clear();
                    }
                    Ok(None)
                }
                Err(e) => {
                    eprintln!("[agent_spend] 내역으로 사용액을 다시 세지 못했습니다: {e}");
                    // 내역을 못 읽더라도 빈 장부를 새 기준점과 함께 고정해 무한 손상 루프를 막는다.
                    if replace_rebuilt_locked(&path, &owner, BTreeMap::new(), clock)? {
                        crate::session::clear();
                        return Ok(Some(refill_failed()));
                    }
                    Ok(None)
                }
            }
        }
    }
}

/// 사람이 내역을 확인한 뒤 결말 모름 예약을 AI 예산에서 뺀다. 울타리를 넓히는 일이라 비밀번호가 필요하다.
/// `expected`는 화면에 보인 금액(USDC)이다. 그 사이 바뀌었으면 확인하지 않은 건까지 빼지 않도록 거절한다.
#[tauri::command]
pub(crate) async fn release_unresolved(
    agent: String,
    expected: String,
    password: Option<String>,
) -> Result<(), String> {
    require_password(password).await?;
    let owner = crate::wallet::identity::current_root_owner()?;
    let chain = crate::chain::active_chain();
    let Some(m) = crate::agents::mandate_for(&agent, chain.chain_id, &owner)? else {
        return Ok(());
    };
    let released = update(&owner, chain.chain_id, |o, clock| {
        let now = o
            .mandates
            .get(&m.stem)
            .map_or(Ok(U256::ZERO), |u| u.unresolved(clock.now))?;
        // 그 사이 모두 정리됐으면 뺄 것이 없다.
        if now.is_zero() {
            return Ok(false);
        }
        if super::usdc_text(now, chain.usdc_decimals) != expected {
            return Err(amount_changed());
        }
        o.release_unresolved(&m.stem, clock.now)
    })
    .await?;
    if released {
        crate::session::clear();
    }
    Ok(())
}
