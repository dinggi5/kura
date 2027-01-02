// 한도·금액 십진 문자열을 최소 단위 U256으로 읽는 규칙.
use crate::i18n::{tf, ts};
use alloy::primitives::{
    utils::{parse_ether, parse_units},
    U256,
};

/// 설정 파일에서 한도를 복구하지 못했음을 나타내는 빈 값 센티널.
pub(crate) const LIMIT_UNKNOWN: &str = "";

pub(super) fn mainnet_unlimited_err() -> String {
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
    // 음수 판정을 위해 선행 `-`만 떼어 숫자를 검증하고, `+` 기호는 거부한다.
    if t.starts_with('+') {
        return Err(ts!("숫자로 입력해 주십시오", "Enter a number").into());
    }
    let body = t.strip_prefix('-').unwrap_or(t);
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
