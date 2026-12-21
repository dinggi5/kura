// 위임장·프로젝트 예산 사용액 장부(소유자별 결정적 정렬, 예약 → 확정 | 환불 1회).
// 서명 전에 예약하고, 확실히 나가지 않았거나 온체인에서 미지출이 확정되면 같은 요청 id당 한 번만 돌려준다.

mod ledger;
mod rebuild;
pub(crate) mod reconcile;
pub(crate) mod repair;
#[cfg(test)]
mod tests;

pub(crate) use ledger::*;

use crate::integrity::Check;
use crate::policy::WalletOwner;
use crate::store::{current_day, jigap_dir, now_secs, write_atomic_durable, DurableError};
use std::path::{Path, PathBuf};

/// 장부 읽기-검사-쓰기를 직렬화한다. 네트워크 대기는 이 잠금 밖에서 한다.
pub(crate) static LEDGER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 장부 파일 상한(바이트). 넘으면 손상으로 보고 결제를 막는다.
const LEDGER_MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clock {
    pub(crate) today: u64,
    pub(crate) now: u64,
}

impl Clock {
    pub(crate) fn now() -> Self {
        Self {
            today: current_day(),
            now: now_secs(),
        }
    }
}

pub(crate) fn ledger_path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(crate::policy::chain_file_name(chain_id, "agent_spend")))
}

/// 판 번호를 먼저 확인한 뒤 원문에서 다시 읽어 중복 키까지 거부한다.
pub(crate) fn parse_ledger(raw: &str, today: u64) -> Result<AgentSpendFile, String> {
    let file = parse_format(raw)?;
    validate(&file, today)?;
    Ok(file)
}

/// 날짜를 빼고 형식·금액만 확인한다. 실패는 모두 손상이다.
pub(crate) fn parse_format(raw: &str) -> Result<AgentSpendFile, String> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| damaged())?;
    if value.get("v").and_then(|v| v.as_u64()) != Some(u64::from(LEDGER_VERSION)) {
        return Err(damaged());
    }
    let file: AgentSpendFile = serde_json::from_str(raw).map_err(|_| damaged())?;
    validate_format(&file).map_err(|_| damaged())?;
    Ok(file)
}

/// 키체인 기준점과 어긋난 장부(삭제·되돌림·수정)는 손상과 같이 막고 사람의 «새로 시작» 을 기다린다.
pub(crate) fn read_raw(path: &Path) -> Result<Option<String>, String> {
    let raw = match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(damaged()),
        Ok(m) if !m.is_file() || m.len() > LEDGER_MAX_BYTES => return Err(damaged()),
        Ok(_) => Some(std::fs::read_to_string(path).map_err(|_| damaged())?),
    };
    match crate::integrity::check(path, raw.as_deref().map(str::as_bytes)) {
        Ok(Check::Broken) | Err(_) => Err(damaged()),
        Ok(_) => Ok(raw),
    }
}

pub(crate) fn read_ledger(path: &Path, today: u64) -> Result<AgentSpendFile, String> {
    match read_raw(path)? {
        None => Ok(AgentSpendFile::default()),
        Some(raw) => parse_ledger(&raw, today),
    }
}

pub(crate) fn serialize(file: &AgentSpendFile) -> Result<String, String> {
    serde_json::to_string_pretty(file).map_err(|_| invalid())
}

/// 디렉터리 동기화까지 끝나야 성공이다. 교체만 되고 동기화에 실패하면 이전 내용으로 되돌린다.
/// 키체인 기준점도 함께 옮긴다.
pub(crate) fn commit(path: &PathBuf, before: Option<&str>, after: &str) -> Result<(), String> {
    let write = || match write_atomic_durable(path, after.as_bytes()) {
        Ok(()) => Ok(()),
        Err(DurableError::NotWritten(e)) => Err(e),
        Err(DurableError::NotDurable(e)) => {
            match before {
                Some(b) => {
                    let _ = crate::integrity::commit(
                        path,
                        b.as_bytes(),
                        || crate::store::write_atomic(path, b.as_bytes()),
                        |e| e,
                    );
                }
                // 파일이 없던 상태로 돌아가므로 기준점도 함께 지운다.
                None => {
                    if std::fs::remove_file(path).is_ok() {
                        let _ = crate::integrity::forget(path);
                    }
                }
            }
            Err(e)
        }
    };
    crate::integrity::commit(path, after.as_bytes(), write, |e| e)
}

/// 미지출 확정·끊긴 예약을 반영하고 오래된 기록을 지운다.
fn refresh(o: &mut OwnerAgentSpend, clock: Clock) -> Result<(), String> {
    let unspent = if reconcile::needs_history(o, clock.today) {
        reconcile::unspent_links()
    } else {
        Default::default()
    };
    reconcile::apply(o, clock.today, clock.now, &unspent, reconcile::attempt_hint)?;
    o.prune(clock.today, clock.now);
    Ok(())
}

/// 잠금 안에서 소유자 장부를 고친다. 바뀐 것이 없으면 쓰지 않고, `f`가 실패하면 아무것도 쓰지 않는다.
pub(crate) async fn update<T>(
    owner: &WalletOwner,
    chain_id: u64,
    f: impl FnOnce(&mut OwnerAgentSpend, Clock) -> Result<T, String>,
) -> Result<T, String> {
    let _g = LEDGER_LOCK.lock().await;
    update_locked(&ledger_path(chain_id)?, owner, Clock::now(), f)
}

pub(crate) fn update_locked<T>(
    path: &PathBuf,
    owner: &WalletOwner,
    clock: Clock,
    f: impl FnOnce(&mut OwnerAgentSpend, Clock) -> Result<T, String>,
) -> Result<T, String> {
    let raw = read_raw(path)?;
    let mut file = match &raw {
        None => AgentSpendFile::default(),
        Some(r) => parse_ledger(r, clock.today)?,
    };
    let before = serialize(&file)?;
    let mut entry = file.by_owner.remove(owner.as_str()).unwrap_or_default();
    refresh(&mut entry, clock)?;
    let out = f(&mut entry, clock)?;
    if entry != OwnerAgentSpend::default() {
        file.by_owner.insert(owner.to_string(), entry);
    }
    let after = serialize(&file)?;
    if after != before {
        commit(path, raw.as_deref(), &after)?;
    }
    Ok(out)
}

/// 잠금 없이 읽은 사본(미지출 확정 반영). 원자 교체 파일이라 쓰는 도중의 내용을 보지 않는다.
pub(crate) fn snapshot(owner: &WalletOwner, chain_id: u64) -> Result<OwnerAgentSpend, String> {
    let clock = Clock::now();
    let mut file = read_ledger(&ledger_path(chain_id)?, clock.today)?;
    let mut entry = file.by_owner.remove(owner.as_str()).unwrap_or_default();
    refresh(&mut entry, clock)?;
    Ok(entry)
}

/// 승인 결말을 장부에 적는다. `link`가 있으면(서명·제출이 있었으면) 확정, 없으면 1회 환불.
/// 실패해도 결제 흐름은 막지 않는다 — 남은 예약은 다음 정리에서 시도 기록으로 맞춘다.
pub(crate) async fn settle(
    owner: &WalletOwner,
    chain_id: u64,
    request_id: &str,
    link: Option<&str>,
) {
    let result = update(owner, chain_id, |o, _| {
        Ok(match link {
            Some(l) => o.mark_spent(request_id, l),
            None => o.refund(request_id)?,
        })
    })
    .await;
    if let Err(e) = result {
        eprintln!("[agent_spend] 사용액 결말 기록 실패: {e}");
    }
}

/// 사람이 읽는 USDC 십진 문자열(끝의 0 제거).
pub(crate) fn usdc_text(v: alloy::primitives::U256, decimals: u8) -> String {
    let s = alloy::primitives::utils::format_units(v, decimals).unwrap_or_else(|_| "0".into());
    match s.split_once('.') {
        Some((i, f)) => {
            let f = f.trim_end_matches('0');
            if f.is_empty() {
                i.to_string()
            } else {
                format!("{i}.{f}")
            }
        }
        None => s,
    }
}

#[cfg(test)]
#[path = "integrity_tests.rs"]
mod integrity_tests;
