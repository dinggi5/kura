use super::{fees::Fees, BalanceChange, SimError};
use alloy::primitives::U256;

const ETH: (&str, u8) = ("ETH", 18);
const USDC: (&str, u8) = ("USDC", 6);

fn change(
    role: &'static str,
    (token, decimals): (&str, u8),
    before: U256,
    after: U256,
    expected: U256,
) -> Result<BalanceChange, SimError> {
    let debit = role == "sender";
    let delta = if debit {
        before.checked_sub(after)
    } else {
        after.checked_sub(before)
    };
    if delta != Some(expected) {
        return Err(SimError::mismatch("BALANCE_DELTA"));
    }
    Ok(BalanceChange {
        role,
        token: token.to_string(),
        before: before.to_string(),
        after: after.to_string(),
        delta: if debit && !expected.is_zero() {
            format!("-{expected}")
        } else {
            expected.to_string()
        },
        decimals,
        estimated: true,
    })
}

fn eth_debit(balance: U256, value: U256, fees: Fees) -> Result<BalanceChange, SimError> {
    if fees.estimated > fees.ceiling {
        return Err(SimError::mismatch("FEE_CEILING"));
    }
    let need = value.checked_add(fees.ceiling).ok_or(SimError::OVERFLOW)?;
    if balance < need {
        return Err(SimError::failed("ETH_BALANCE"));
    }
    let debit = value
        .checked_add(fees.estimated)
        .ok_or(SimError::OVERFLOW)?;
    let after = balance
        .checked_sub(debit)
        .ok_or(SimError::failed("ETH_BALANCE"))?;
    change("sender", ETH, balance, after, debit)
}

pub(super) fn eth(
    sender: U256,
    recipient: U256,
    value: U256,
    fees: Fees,
) -> Result<Vec<BalanceChange>, SimError> {
    let after = recipient.checked_add(value).ok_or(SimError::OVERFLOW)?;
    Ok(vec![
        eth_debit(sender, value, fees)?,
        change("recipient", ETH, recipient, after, value)?,
    ])
}

pub(super) fn usdc(
    sender: U256,
    recipient: U256,
    amount: U256,
    gas: Option<(U256, Fees)>,
) -> Result<Vec<BalanceChange>, SimError> {
    let from_after = sender
        .checked_sub(amount)
        .ok_or(SimError::failed("USDC_BALANCE"))?;
    let to_after = recipient.checked_add(amount).ok_or(SimError::OVERFLOW)?;
    let role = if gas.is_some() { "recipient" } else { "seller" };
    let mut changes = vec![
        change("sender", USDC, sender, from_after, amount)?,
        change(role, USDC, recipient, to_after, amount)?,
    ];
    if let Some((balance, fees)) = gas {
        changes.push(eth_debit(balance, U256::ZERO, fees)?);
    }
    Ok(changes)
}

pub(super) fn erc20(
    (token, decimals): (String, u8),
    sender: U256,
    recipient: U256,
    amount: U256,
    (eth, fees): (U256, Fees),
) -> Result<Vec<BalanceChange>, SimError> {
    let token = (token.as_str(), decimals);
    let from_after = sender
        .checked_sub(amount)
        .ok_or(SimError::failed("TOKEN_BALANCE"))?;
    let to_after = recipient.checked_add(amount).ok_or(SimError::OVERFLOW)?;
    Ok(vec![
        change("sender", token, sender, from_after, amount)?,
        change("recipient", token, recipient, to_after, amount)?,
        eth_debit(eth, U256::ZERO, fees)?,
    ])
}
