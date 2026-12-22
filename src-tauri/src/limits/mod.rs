// 거래 한도 — 단일·일일 한도 검사 및 일일 사용액 장부(~/.jigap/spend.json).
pub(crate) mod ledger;
mod recover;
mod storage;
use storage::{read_ledger, read_ledger_loaded, spend_path};

use crate::finance::{FinancePermit, FINANCE_GATE};
use crate::i18n::{tf, ts};
use crate::integrity::WriteErr;
use crate::policy::WalletOwner;
use alloy::primitives::{
    utils::{format_ether, format_units, parse_ether, parse_units},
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

pub(crate) async fn reserve_spend(
    permit: &FinancePermit<'_>,
    owner: &WalletOwner,
    token: &str,
    value: U256,
    single: U256,
    daily: U256,
    decimals: u8,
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
    })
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
    storage::write_anchored(
        path,
        after.as_bytes(),
        || match crate::store::write_atomic_durable(path, after.as_bytes()) {
            Ok(()) => Ok(()),
            Err(crate::store::DurableError::NotWritten(e)) => Err(WriteErr::NotWritten(e)),
            // 파일은 교체됐으나 디렉터리 fsync에 실패하면 예약 전 상태로 되돌리고 결제를 거절한다.
            Err(crate::store::DurableError::NotDurable(e)) => {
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
                Err(WriteErr::Uncertain(e))
            }
        },
        |e| e,
    )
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
        ledger::apply_refund_once(file, &res.owner, res.day, &res.id, res.is_usdc, res.amount)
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
        || crate::store::write_atomic(&path, json.as_bytes()).map_err(WriteErr::NotWritten),
        |e| e,
    )?;
    Ok(true)
}

/// 설정 파일에서 한도를 복구하지 못했음을 나타내는 빈 값 센티널.
pub(crate) const LIMIT_UNKNOWN: &str = "";

fn mainnet_unlimited_err() -> String {
    ts!(
        "메인넷에서는 한도를 0(무제한)으로 둘 수 없어 결제를 막았습니다. 설정에서 한도를 0보다 크게 저장해 주십시오.",
        "Payments are blocked because Base Mainnet doesn't allow a 0 (unlimited) limit. Save a limit greater than 0 in Settings."
    )
    .into()
}

/// 결제 직전 한도 문자열을 파싱한다. `LIMIT_UNKNOWN`(빈 값)이거나 무제한 비허용 체인의 0이면 차단한다.
pub(crate) fn parse_limit_usdc(s: &str, dec: u8, allow_unlimited: bool) -> Result<U256, String> {
    limit_known(s)?;
    let v = parse_usdc_nonneg(s, dec)?;
    if !allow_unlimited && v.is_zero() {
        return Err(mainnet_unlimited_err());
    }
    Ok(v)
}

pub(crate) fn parse_limit_eth(s: &str, allow_unlimited: bool) -> Result<U256, String> {
    limit_known(s)?;
    let v = parse_eth_nonneg(s)?;
    if !allow_unlimited && v.is_zero() {
        return Err(mainnet_unlimited_err());
    }
    Ok(v)
}

fn limit_known(s: &str) -> Result<(), String> {
    if s.trim() == LIMIT_UNKNOWN {
        return Err(ts!(
            "설정에서 한도를 읽지 못해 결제를 막았습니다. 설정에서 한도를 다시 저장해 주십시오.",
            "Payments are blocked because your limits couldn't be read. Save your limits again in Settings."
        )
        .into());
    }
    Ok(())
}

/// 십진수 형식, 소수 자릿수, 정수부 길이를 검증한다.
/// alloy `parse_units`가 초과 소수를 절삭하거나 곱셈 오버플로로 감는 동작과 `"."`를 0으로 읽는 동작을 차단한다.
fn check_decimals(s: &str, dec: u8) -> Result<(), String> {
    let t = s.trim();
    // 부호·숫자·소수점 하나만 허용하며 숫자가 최소 한 자리 있어야 한다.
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if !body.bytes().any(|b| b.is_ascii_digit())
        || !body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || body.matches('.').count() > 1
    {
        return Err(ts!("숫자로 입력해 주십시오", "Enter a number").into());
    }
    let frac = t
        .split_once('.')
        .map(|(_, f)| f.trim_end_matches('0'))
        .unwrap_or("");
    if frac.len() > dec as usize {
        return Err(tf!(
            "소수점 아래는 {dec}자리까지만 쓸 수 있습니다",
            "Use at most {dec} digits after the decimal point"
        ));
    }
    // 정수부 + 소수 자릿수 <= 77로 제한해 10^77 < 2^256 범위에서 오버플로를 방지한다.
    let int = t.split_once('.').map_or(t, |(i, _)| i);
    let int = int.trim_start_matches(['+', '-']).trim_start_matches('0');
    if int.len() + dec as usize > 77 {
        return Err(ts!("금액이 너무 큽니다", "That amount is too large").into());
    }
    Ok(())
}

/// USDC 금액·한도를 최소 단위 U256으로 파싱한다.
/// alloy `parse_units`의 음수 2의 보수 변환을 막기 위해 음수를 거부한다.
pub(crate) fn parse_usdc_nonneg(s: &str, dec: u8) -> Result<U256, String> {
    check_decimals(s, dec)?;
    let pu = parse_units(s.trim(), dec).map_err(|e| {
        tf!(
            "금액 형식이 올바르지 않습니다: {e}",
            "That amount isn't a valid number: {e}"
        )
    })?;
    if pu.is_negative() {
        return Err(ts!(
            "음수 금액은 허용되지 않습니다",
            "A negative amount isn't allowed"
        )
        .into());
    }
    Ok(pu.get_absolute())
}

/// ETH 금액·한도를 wei U256으로 파싱한다(음수 거부).
pub(crate) fn parse_eth_nonneg(s: &str) -> Result<U256, String> {
    let t = s.trim();
    if t.starts_with('-') {
        return Err(ts!(
            "음수 금액은 허용되지 않습니다",
            "A negative amount isn't allowed"
        )
        .into());
    }
    check_decimals(t, 18)?;
    parse_ether(t).map_err(|e| {
        tf!(
            "금액 형식이 올바르지 않습니다: {e}",
            "That amount isn't a valid number: {e}"
        )
    })
}

/// 프론트엔드용 오늘 사용액(십진수).
#[derive(Serialize)]
pub(crate) struct SpendView {
    usdc: String,
    eth: String,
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
    Ok(SpendView {
        usdc: format_units(usdc_raw, chain.usdc_decimals).unwrap_or_else(|_| "0".into()),
        eth: format_ether(eth_raw),
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "integrity_tests.rs"]
mod integrity_tests;
