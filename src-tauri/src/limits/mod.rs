// 거래 한도 — 단일·일일 한도 검사 및 일일 사용액 장부(~/.jigap/spend.json).
pub(crate) mod ledger;

use crate::i18n::{tf, ts};
use alloy::primitives::{
    utils::{format_ether, format_units, parse_ether, parse_units},
    U256,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::chain::{active_chain, chain_file};
use crate::store::{current_day, jigap_dir, write_json};

/// 일일 사용액 장부(spend.json)의 읽기-검사-쓰기 직렬화 락.
/// 동시 결제의 일일 한도 우회를 막되, 네트워크 전송은 락 밖에서 수행해 느린 RPC가 전체 결제를 막지 않게 한다.
static SPEND_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn spent_of(spend: &Spend, token: &str) -> U256 {
    let s = if token == "ETH" {
        &spend.eth
    } else {
        &spend.usdc
    };
    s.parse().unwrap_or(U256::ZERO)
}

fn set_spent(spend: &mut Spend, token: &str, v: U256) {
    if token == "ETH" {
        spend.eth = v.to_string();
    } else {
        spend.usdc = v.to_string();
    }
}

/// 일일 한도를 검사하고 사용액을 장부에 선예약한다(reserve-then-execute).
/// 디스크 기록까지 완료되면 예약한 UTC 에포크일을 반환하며, 호출자는 전송 실패 시 `refund_spend`로 환불한다.
pub(crate) async fn reserve_spend(
    token: &str,
    value: U256,
    single: U256,
    daily: U256,
    decimals: u8,
) -> Result<u64, String> {
    // 단일 인스턴스 잠금을 확보하지 못한 상태에서는 동시 인스턴스 간 장부 충돌을 막기 위해 결제를 차단한다.
    if !crate::store::app_lock_held() {
        return Err(ts!(
            "다른 Kura 가 같은 지갑을 쓰고 있지 않은지 확인하지 못해 결제를 막았어요. ~/.jigap/app.lock 을 만들 수 있는지(권한) 확인하고 앱을 다시 시작해 주세요.",
            "Payments are blocked because Kura couldn't confirm it's the only copy using this wallet. Check that ~/.jigap/app.lock can be created (permissions), then restart the app."
        )
        .into());
    }
    let _g = SPEND_LOCK.lock().await;
    let mut spend = spend_for_reserve().ok_or_else(|| {
        ts!(
            "오늘 쓴 금액 장부를 읽지 못해 결제를 막았어요. 한도를 지킬 수 없어서예요 — 내일(UTC) 새 장부로 풀리거나, 파일을 고치면 됩니다.",
            "Couldn't read today's spending ledger, so the payment was blocked — the limits can't be enforced without it. It clears with a fresh ledger tomorrow (UTC), or once the file is fixed."
        )
        .to_string()
    })?;
    let spent = spent_of(&spend, token);
    enforce_caps_with_policy(
        value,
        single,
        spent,
        daily,
        token,
        decimals,
        active_chain().testnet,
    )?;
    let before = serde_json::to_string_pretty(&spend).map_err(|e| e.to_string())?;
    set_spent(&mut spend, token, spent.saturating_add(value));
    // 자금 이동 전 예약 내역을 디스크까지 영속화한다(실패 시 잘못된 한도 환불 방지를 위해 Err 반환).
    let json = serde_json::to_string_pretty(&spend).map_err(|e| e.to_string())?;
    commit_reservation(&spend_path()?, &before, &json).map(|()| spend.day)
}

/// 예약한 장부를 디스크에 영속 기록한다.
fn commit_reservation(path: &PathBuf, before: &str, after: &str) -> Result<(), String> {
    match crate::store::write_atomic_durable(path, after.as_bytes()) {
        Ok(()) => Ok(()),
        Err(crate::store::DurableError::NotWritten(e)) => Err(e),
        // 파일은 교체됐으나 디렉터리 fsync에 실패하면 예약 전 내용으로 롤백하고 결제를 거절한다.
        Err(crate::store::DurableError::NotDurable(e)) => {
            let _ = crate::store::write_atomic(path, before.as_bytes());
            Err(e)
        }
    }
}

/// 전송·서명 실패 시 선예약한 사용액을 환불한다.
/// 자정을 넘어 장부가 리셋된 뒤 새 날의 사용액을 깎지 않도록 예약한 UTC 날이 일치할 때만 차감한다.
pub(crate) async fn refund_spend(token: &str, value: U256, reserved_day: u64) {
    let _g = SPEND_LOCK.lock().await;
    // 손상된 장부를 덮어쓰지 않도록 읽기에 실패하면 환불을 건너뛴다.
    let Some(mut spend) = spend_for_reserve() else {
        return;
    };
    if spend.day != reserved_day {
        return;
    }
    let spent = spent_of(&spend, token);
    set_spent(&mut spend, token, spent.saturating_sub(value));
    let _ = spend_path().and_then(|p| write_json(p, &spend));
}

/// 온체인 확인으로 미지출이 확정된 결제의 한도를 기록 키당 1회만 환불한다.
/// 예약한 날이 지났거나 이미 환불한 키, 또는 장부 읽기 실패 시 false를 반환한다.
pub(crate) async fn refund_once(token: &str, value: U256, day: u64, key: &str) -> bool {
    let _g = SPEND_LOCK.lock().await;
    let Some(mut spend) = spend_for_reserve() else {
        return false;
    };
    if !apply_refund_once(&mut spend, token, value, day, key) {
        return false;
    }
    spend_path().and_then(|p| write_json(p, &spend)).is_ok()
}

/// 기록 키당 1회 환불을 장부에 적용한다.
fn apply_refund_once(spend: &mut Spend, token: &str, value: U256, day: u64, key: &str) -> bool {
    if spend.day != day || key.is_empty() || spend.refunded.iter().any(|k| k == key) {
        return false;
    }
    let spent = spent_of(spend, token);
    set_spent(spend, token, spent.saturating_sub(value));
    spend.refunded.push(key.to_string());
    true
}

/// 설정 파일에서 한도를 복구하지 못했음을 나타내는 빈 값 센티널.
pub(crate) const LIMIT_UNKNOWN: &str = "";

fn mainnet_unlimited_err() -> String {
    ts!(
        "메인넷에서는 한도를 0(무제한)으로 둘 수 없어 결제를 막았어요. 설정에서 한도를 0보다 크게 저장해 주세요.",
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
            "설정에서 한도를 읽지 못해 결제를 막았어요. 설정에서 한도를 다시 저장해 주세요.",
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
        return Err(ts!("숫자로 입력해 주세요", "Enter a number").into());
    }
    let frac = t.split_once('.').map(|(_, f)| f.trim_end_matches('0')).unwrap_or("");
    if frac.len() > dec as usize {
        return Err(tf!(
            "소수점 아래는 {dec}자리까지만 쓸 수 있어요",
            "Use at most {dec} digits after the decimal point"
        ));
    }
    // 정수부 + 소수 자릿수 <= 77로 제한해 10^77 < 2^256 범위에서 오버플로를 방지한다.
    let int = t.split_once('.').map_or(t, |(i, _)| i);
    let int = int.trim_start_matches(['+', '-']).trim_start_matches('0');
    if int.len() + dec as usize > 77 {
        return Err(ts!("금액이 너무 커요", "That amount is too large").into());
    }
    Ok(())
}

/// USDC 금액·한도를 최소 단위 U256으로 파싱한다.
/// alloy `parse_units`의 음수 2의 보수 변환을 막기 위해 음수를 거부한다.
pub(crate) fn parse_usdc_nonneg(s: &str, dec: u8) -> Result<U256, String> {
    check_decimals(s, dec)?;
    let pu = parse_units(s.trim(), dec).map_err(|e| {
        tf!(
            "금액 형식 오류: {e}",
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
            "금액 형식 오류: {e}",
            "That amount isn't a valid number: {e}"
        )
    })
}

/// 일일 누적 사용액 장부(base unit U256 문자열, UTC `day` 변경 시 리셋).
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Spend {
    pub(crate) day: u64,
    pub(crate) usdc: String,
    pub(crate) eth: String,
    /// 온체인 확인으로 환불 완료한 내역 키 목록(동일 기록 이중 환불 방지, 날짜 변경 시 초기화).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) refunded: Vec<String>,
}

/// 프론트엔드용 오늘 사용액(십진수).
#[derive(Serialize)]
pub(crate) struct SpendView {
    usdc: String,
    eth: String,
}

pub(crate) fn spend_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(chain_file("spend")))
}

/// 예약·환불용 오늘 장부를 읽는다.
/// 오늘 수정된 장부가 손상돼 읽을 수 없으면 None을 반환해 결제를 차단(fail-closed)하며,
/// 어제 이전 파일이면 새 날 장부로 초기화한다.
fn spend_for_reserve() -> Option<Spend> {
    let path = spend_path().ok()?;
    let raw = match fs::read_to_string(&path) {
        Ok(t) => Some(Ok(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Err(())),
    };
    let mtime_day = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() / 86_400);
    judge_spend(raw, mtime_day, current_day())
}

/// 장부 파일 상태(`raw`)와 수정일(`mtime_day`)을 기준으로 오늘 장부를 판정한다.
fn judge_spend(
    raw: Option<Result<String, ()>>,
    mtime_day: Option<u64>,
    today: u64,
) -> Option<Spend> {
    let fresh = Spend {
        day: today,
        usdc: "0".into(),
        eth: "0".into(),
        ..Default::default()
    };
    // `U256::from_str("")`은 Ok(0)이므로 빈 문자열과 비숫자 금액 필드를 손상으로 거부한다.
    let amount_ok = |v: &str| !v.trim().is_empty() && v.parse::<U256>().is_ok();
    let parsed = match raw {
        None => return Some(fresh),
        Some(Ok(t)) => serde_json::from_str::<Spend>(&t)
            .ok()
            .filter(|s| amount_ok(&s.usdc) && amount_ok(&s.eth)),
        Some(Err(())) => None,
    };
    match parsed {
        Some(s) if s.day == today => Some(s),
        Some(_) => Some(fresh),
        None if mtime_day.is_some_and(|d| d < today) => Some(fresh),
        None => None,
    }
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
            "단일 거래 한도({s} {unit})를 초과했습니다",
            "Over the per-payment limit ({s} {unit})"
        ));
    }
    if !daily_cap.is_zero() && spent_today.saturating_add(amount) > daily_cap {
        let remaining = daily_cap.saturating_sub(spent_today);
        let r = format_units(remaining, decimals).unwrap_or_default();
        return Err(tf!(
            "오늘 한도를 초과했습니다 — 남은 한도 {r} {unit}",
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
    enforce_caps_with_policy(amount, single_cap, spent_today, daily_cap, unit, decimals, true)
}

/// 오늘 누적 사용액을 십진수로 반환한다.
/// 결제 검사와 동일한 `spend_for_reserve` 기준으로 판정하며, 장부 손상 시 오류를 반환한다.
#[tauri::command]
pub(crate) fn get_today_spend() -> Result<SpendView, String> {
    let s = spend_for_reserve().ok_or_else(|| {
        ts!(
            "오늘 쓴 금액 기록을 읽지 못했어요.",
            "Couldn't read today's spending record."
        )
        .to_string()
    })?;
    let usdc_raw: U256 = s.usdc.parse().unwrap_or(U256::ZERO);
    let eth_raw: U256 = s.eth.parse().unwrap_or(U256::ZERO);
    Ok(SpendView {
        usdc: format_units(usdc_raw, active_chain().usdc_decimals).unwrap_or_else(|_| "0".into()),
        eth: format_ether(eth_raw),
    })
}

#[cfg(test)]
mod tests;
