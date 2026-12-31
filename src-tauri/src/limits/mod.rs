// 거래 한도 — 단일·일일 한도 검사 및 일일 사용액 장부(~/.kura/spend.json).
pub(crate) mod ledger;
mod parse;
mod recover;
mod storage;
pub(crate) use parse::{
    parse_eth_nonneg, parse_limit_eth, parse_limit_usdc, parse_usdc_nonneg, LIMIT_UNKNOWN,
};
use parse::mainnet_unlimited_err;
use storage::{read_ledger, read_ledger_loaded, spend_path};

use crate::finance::{FinancePermit, FINANCE_GATE};
use crate::i18n::{tf, ts};
use crate::integrity::WriteErr;
use crate::policy::WalletOwner;
use alloy::primitives::{
    utils::{format_ether, format_units},
    U256,
};
use ledger::{Reservation, SpendFileV2};
use serde::Serialize;
use std::path::PathBuf;

use crate::chain::active_chain;
use crate::store::current_day;

/// 사용액 장부가 기준점과 어긋나 당일 자동 승인이 정지된 상태의 오류 코드.
pub(crate) const SPEND_RECOVERED: &str = "SPEND_RECOVERED";

/// 일일 사용액 장부(spend.json)의 읽기-검사-쓰기 직렬화 락.
/// 동기 I/O만 수행하므로 조회 경로도 같은 락 안에서 디스크·기준점을 원자적으로 대조한다.
static SPEND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn spend_guard() -> std::sync::MutexGuard<'static, ()> {
    SPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 기준점 불일치로 오늘 자동 승인이 멈춰 있는지 확인한다. 키체인 접근 실패는 오류로 전파한다.
pub(crate) fn is_autopay_recovered(chain_id: u64) -> Result<bool, String> {
    let _g = spend_guard();
    let day = current_day();
    Ok(read_ledger(chain_id, day)?.recovered_day == Some(day))
}

/// 오늘 이 소유자의 세션 자율 승인 USDC 사용액(최소 단위).
pub(crate) fn auto_spent_today(chain_id: u64, owner: &WalletOwner) -> Result<U256, String> {
    let _g = spend_guard();
    let day = current_day();
    ledger::auto_today(&read_ledger(chain_id, day)?, owner, day)
}

/// 한도를 검사하고 오늘 사용액을 예약한다.
/// `auto_daily`가 있으면 세션 자율 승인이므로 자율 하루 한도까지 같은 잠금 안에서 확인하고 함께 예약한다.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn reserve_spend(
    permit: &FinancePermit<'_>,
    owner: &WalletOwner,
    token: &str,
    value: U256,
    single: U256,
    daily: U256,
    decimals: u8,
    auto_daily: Option<U256>,
) -> Result<Reservation, String> {
    let _g = spend_guard();
    let chain = active_chain();
    let day = current_day();
    let path = spend_path(chain.chain_id)?;
    let loaded = read_ledger_loaded(chain.chain_id, day)?;
    let mut file = loaded.file;
    if file.recovered_day == Some(day) && permit.op() == crate::finance::FinanceOp::AutoApproval {
        return Err(recovered_message());
    }
    let (usdc, eth) = ledger::effective_today_totals(&file, owner, day)?;
    let is_usdc = token == "USDC";
    enforce_caps_with_policy(
        value,
        single,
        if is_usdc { usdc } else { eth },
        daily,
        token,
        decimals,
        chain.testnet,
    )?;
    // 기준점 불일치로 복구된 직후에는 기준점이 지워지지 않도록 복구 스냅샷을 롤백 본으로 유지한다.
    let before = (loaded.existed || loaded.recovered_counted.is_some())
        .then(|| serde_json::to_string_pretty(&file))
        .transpose()
        .map_err(|e| e.to_string())?;
    ledger::apply_reserve(&mut file, owner, day, is_usdc, value)?;
    if let Some(auto_daily) = auto_daily {
        // 소액 반복이 하루 한도 전체를 쓰지 못하게 자율 사용액을 따로 센다. 넘으면 사람 승인으로 넘긴다.
        if !is_usdc || !ledger::apply_auto_reserve(&mut file, owner, day, value, auto_daily)? {
            return Err(crate::session::NEEDS_PASSWORD.into());
        }
    }
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    FINANCE_GATE
        .validate_before_commit(
            permit,
            permit.op() == crate::finance::FinanceOp::AutoApproval,
        )
        .map_err(|e| e.user_message())?;
    commit_reservation(&path, before.as_deref(), &json)?;
    Ok(Reservation {
        id: crate::history::new_record_id(),
        owner: owner.clone(),
        chain_id: chain.chain_id,
        day,
        is_usdc,
        amount: value,
        auto: auto_daily.is_some(),
    })
}

pub(crate) fn is_recovered_message(msg: &str) -> bool {
    msg == recovered_message()
}

fn recovered_message() -> String {
    ts!(
        "사용액 장부가 앱 밖에서 바뀌어 거래 내역으로 오늘 사용액을 다시 셌습니다. 오늘은 자동 승인 없이 직접 승인한 결제만 진행합니다.",
        "The spending ledger was changed outside the app, so today's spending was recounted from your activity. Only payments you approve yourself go through today."
    )
    .into()
}

/// 예약한 장부를 디스크에 영속 기록한다. 기준점도 함께 옮긴다.
fn commit_reservation(path: &PathBuf, before: Option<&str>, after: &str) -> Result<(), String> {
    let mut not_durable = false;
    let res = storage::write_anchored(
        path,
        after.as_bytes(),
        || match crate::store::write_atomic_durable(path, after.as_bytes()) {
            Ok(()) => Ok(()),
            Err(crate::store::DurableError::NotWritten(e)) => Err(WriteErr::NotWritten(e)),
            Err(crate::store::DurableError::NotDurable(e)) => {
                not_durable = true;
                Err(WriteErr::Uncertain(e))
            }
        },
        |e| e,
    );
    // 파일은 교체됐으나 디렉터리 fsync에 실패하면 잠금 재진입 없이 예약 전 상태로 되돌리고 결제를 거절한다.
    if res.is_err() && not_durable {
        match before {
            Some(b) => {
                let _ = storage::write_anchored(
                    path,
                    b.as_bytes(),
                    || {
                        crate::store::write_atomic(path, b.as_bytes())
                            .map_err(WriteErr::NotWritten)
                    },
                    |e| e,
                );
            }
            None => {
                if std::fs::remove_file(path).is_ok() {
                    let _ = crate::integrity::forget(path);
                }
            }
        }
    }
    res
}

pub(crate) async fn refund_reservation(res: &Reservation) -> Result<bool, String> {
    refund_once(res, None).await
}

// 확인 작업은 장부 잠금을 기다리는 동안에도 봉인 정책이 바뀔 수 있다.
pub(crate) async fn refund_once(
    res: &Reservation,
    scan_epoch: Option<u64>,
) -> Result<bool, String> {
    let _g = spend_guard();
    if scan_epoch
        .is_some_and(|epoch| FINANCE_GATE.seal_blocked() || epoch != FINANCE_GATE.policy_epoch())
    {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    if res.day != current_day() {
        return Ok(false);
    }
    update_refund(res.chain_id, &res.id, |file| {
        ledger::apply_refund_once(
            file,
            &res.owner,
            res.day,
            &res.id,
            res.is_usdc,
            res.amount,
            res.auto,
        )
    })
}

fn update_refund(
    chain_id: u64,
    res_id: &str,
    apply: impl FnOnce(&mut SpendFileV2) -> Result<bool, String>,
) -> Result<bool, String> {
    let path = spend_path(chain_id)?;
    let mut loaded = read_ledger_loaded(chain_id, current_day())?;
    // 내역 재집계 직후에는 합계에 실제로 포함되지 않은 미기록 예약을 차감하지 않는다.
    if let Some(counted) = &loaded.recovered_counted {
        if !counted.contains(res_id) {
            return Ok(false);
        }
    }
    if !apply(&mut loaded.file)? {
        return Ok(false);
    }
    let json = serde_json::to_string_pretty(&loaded.file).map_err(|e| e.to_string())?;
    storage::write_anchored(
        &path,
        json.as_bytes(),
        || storage::durable_write(&path, json.as_bytes()),
        |e| e,
    )?;
    Ok(true)
}

/// 프론트엔드용 오늘 사용액(십진수).
#[derive(Serialize)]
pub(crate) struct SpendView {
    usdc: String,
    eth: String,
    /// `usdc` 중 세션 자율 승인 사용액.
    auto_usdc: String,
}

/// 단일·일일 누적 한도를 검사한다(`allow_unlimited` 가 false 면 0 한도를 거부한다).
pub(crate) fn enforce_caps_with_policy(
    amount: U256,
    single_cap: U256,
    spent_today: U256,
    daily_cap: U256,
    unit: &str,
    decimals: u8,
    allow_unlimited: bool,
) -> Result<(), String> {
    if !allow_unlimited && (single_cap.is_zero() || daily_cap.is_zero()) {
        return Err(mainnet_unlimited_err());
    }
    if !single_cap.is_zero() && amount > single_cap {
        let s = format_units(single_cap, decimals).unwrap_or_default();
        return Err(tf!(
            "건당 한도({s} {unit})를 넘었습니다",
            "Over the per-payment limit ({s} {unit})"
        ));
    }
    if !daily_cap.is_zero() && spent_today.saturating_add(amount) > daily_cap {
        let remaining = daily_cap.saturating_sub(spent_today);
        let r = format_units(remaining, decimals).unwrap_or_default();
        return Err(tf!(
            "하루 한도를 넘었습니다 (오늘 남은 한도 {r} {unit})",
            "Over today's limit — {r} {unit} left"
        ));
    }
    Ok(())
}

/// 단일·일일 누적 한도를 검사한다(무제한 0 허용 모드).
#[cfg(test)]
pub(crate) fn enforce_caps(
    amount: U256,
    single_cap: U256,
    spent_today: U256,
    daily_cap: U256,
    unit: &str,
    decimals: u8,
) -> Result<(), String> {
    enforce_caps_with_policy(
        amount,
        single_cap,
        spent_today,
        daily_cap,
        unit,
        decimals,
        true,
    )
}

/// 오늘 누적 사용액을 십진수로 반환한다.
#[tauri::command]
pub(crate) fn get_today_spend() -> Result<SpendView, String> {
    let owner = crate::wallet::identity::current_root_owner()?;
    let chain = active_chain();
    let today = current_day();
    let _g = spend_guard();
    let file = read_ledger(chain.chain_id, today)?;
    let (usdc_raw, eth_raw) = ledger::effective_today_totals(&file, &owner, today)?;
    let auto_raw = ledger::auto_today(&file, &owner, today)?;
    let usdc = |v: U256| format_units(v, chain.usdc_decimals).unwrap_or_else(|_| "0".into());
    Ok(SpendView {
        usdc: usdc(usdc_raw),
        eth: format_ether(eth_raw),
        auto_usdc: usdc(auto_raw),
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "integrity_tests.rs"]
mod integrity_tests;
