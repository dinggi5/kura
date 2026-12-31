// 금고 온체인 상태를 Multicall3 묶음으로 읽고 공식 팩토리·등록·토큰 순서로 검증한다.
use super::abi::{IKuraVault, IKuraVaultFactory};
use super::{units_text, VaultOnchainState, VaultPolicyView, VaultRole};
use crate::chain::{ChainConfig, IERC20};
use crate::simulate::multicall::{call3, decode_call, Call3, CallResult};
use crate::simulate::rpc::Snapshot;
use crate::simulate::SimError;
use crate::wallet::Account;
use alloy::primitives::{Address, U256};

pub(super) fn check_factory(chain: ChainConfig, res: &CallResult) -> Result<(), SimError> {
    match decode_call::<IKuraVaultFactory::usdcCall>(res) {
        Ok(usdc) if usdc == chain.usdc_address => Ok(()),
        _ => Err(SimError::mismatch("FACTORY_MISMATCH")),
    }
}

pub(super) fn check_registered(res: &CallResult) -> Result<(), SimError> {
    match decode_call::<IKuraVaultFactory::isVaultCall>(res) {
        Ok(true) => Ok(()),
        _ => Err(SimError::mismatch("NOT_KURA_VAULT")),
    }
}

fn check_token(chain: ChainConfig, res: &CallResult) -> Result<(), SimError> {
    match decode_call::<IKuraVault::tokenCall>(res) {
        Ok(token) if token == chain.usdc_address => Ok(()),
        _ => Err(SimError::mismatch("VAULT_TOKEN_MISMATCH")),
    }
}

/// `[factory.usdc(), factory.isVault(vault), vault.token(), vault.owner()]`.
pub(super) fn vault_header_calls(factory: Address, vault: Address) -> Vec<Call3> {
    vec![
        call3(factory, IKuraVaultFactory::usdcCall {}),
        call3(factory, IKuraVaultFactory::isVaultCall { vault }),
        call3(vault, IKuraVault::tokenCall {}),
        call3(vault, IKuraVault::ownerCall {}),
    ]
}

/// 팩토리 → 등록 → 토큰 순서로 확인한 뒤 금고 소유자를 돌려준다.
pub(super) fn decode_vault_header(
    chain: ChainConfig,
    res: &[CallResult],
) -> Result<Address, SimError> {
    let [usdc, registered, token, owner] = res else {
        return Err(SimError::mismatch("MULTICALL_RESPONSE"));
    };
    check_factory(chain, usdc)?;
    check_registered(registered)?;
    check_token(chain, token)?;
    decode_call::<IKuraVault::ownerCall>(owner)
}

pub(super) async fn verify_vault_registered(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
) -> Result<Address, SimError> {
    let factory = chain
        .vault_factory
        .ok_or(SimError::failed("VAULT_UNAVAILABLE"))?;
    let calls = vec![
        call3(factory, IKuraVaultFactory::usdcCall {}),
        call3(factory, IKuraVaultFactory::isVaultCall { vault }),
    ];
    let (res, v_code) = tokio::join!(at.aggregate3(calls), at.has_code(vault));
    let res = res?;
    check_factory(chain, &res[0])?;
    if !v_code? || check_registered(&res[1]).is_err() {
        return Err(SimError::mismatch("NOT_KURA_VAULT"));
    }
    Ok(factory)
}

/// 금고가 아닌 컨트랙트는 하위 호출이 리버트해 묶음 전체가 실패하므로, 그때만 등록 여부를 다시 확인해 원인을 구분한다.
pub(super) async fn vault_batch(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    calls: Vec<Call3>,
) -> Result<Vec<CallResult>, SimError> {
    let res = at.aggregate3(calls).await;
    if matches!(&res, Err(e) if e.code == "EXECUTION_FAILED") {
        verify_vault_registered(at, chain, vault).await?;
    }
    res
}

#[cfg(test)]
pub(super) async fn verify_factory_and_vault(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
) -> Result<Address, SimError> {
    let factory = verify_vault_registered(at, chain, vault).await?;
    check_token(
        chain,
        &at.aggregate3(vec![call3(vault, IKuraVault::tokenCall {})])
            .await?[0],
    )?;
    Ok(factory)
}

fn account_index(accounts: &[Account], address: Address) -> Option<u32> {
    accounts
        .iter()
        .find(|a| a.address.parse::<Address>().ok() == Some(address))
        .map(|a| a.index)
}

/// 화면에 보여 줄 금고 상태 12개 조회. 순서는 `decode_vault_state` 와 맞춘다.
pub(super) fn build_vault_state_calls(
    chain: ChainConfig,
    factory: Address,
    vault: Address,
) -> Vec<Call3> {
    use IKuraVault as V;
    let mut calls = vault_header_calls(factory, vault);
    calls.extend([
        call3(vault, V::pendingOwnerCall {}),
        call3(vault, V::pausedCall {}),
        call3(vault, V::policyCall {}),
        call3(vault, V::periodStateCall {}),
        call3(vault, V::currentPeriodSpentCall {}),
        call3(vault, V::remainingInPeriodCall {}),
        call3(vault, V::maxPullableCall {}),
        call3(chain.usdc_address, IERC20::balanceOfCall { owner: vault }),
    ]);
    calls
}

#[allow(clippy::too_many_arguments)]
pub(super) fn decode_vault_state(
    chain: ChainConfig,
    factory: Address,
    vault: Address,
    block_number: u64,
    block_timestamp: u64,
    connected_at: u64,
    active_addr: Address,
    wallet_accounts: &[Account],
    res: &[CallResult],
) -> Result<VaultOnchainState, SimError> {
    use IKuraVault as V;
    if res.len() != 12 {
        return Err(SimError::mismatch("MULTICALL_RESPONSE"));
    }
    let owner = decode_vault_header(chain, &res[..4])?;
    let pending = decode_call::<V::pendingOwnerCall>(&res[4])?;
    let paused = decode_call::<V::pausedCall>(&res[5])?;
    let policy = decode_call::<V::policyCall>(&res[6])?;
    let period = decode_call::<V::periodStateCall>(&res[7])?;
    let spent = decode_call::<V::currentPeriodSpentCall>(&res[8])?;
    let remaining = decode_call::<V::remainingInPeriodCall>(&res[9])?;
    let max_pull = decode_call::<V::maxPullableCall>(&res[10])?;
    let balance = decode_call::<IERC20::balanceOfCall>(&res[11])?;
    let dec = chain.usdc_decimals;
    let usdc = |v: U256| (units_text(v, dec), v.to_string());
    let owner_account_index = account_index(wallet_accounts, owner);
    let (is_owner, is_spender) = (active_addr == owner, active_addr == policy.spender);
    let unlimited = policy.validUntil == u64::MAX;
    let (per_tx, period_limit) = (
        usdc(U256::from(policy.perTxLimit)),
        usdc(U256::from(policy.periodLimit)),
    );
    let ((balance_usdc, balance_units), (spent_usdc, spent_units)) =
        (usdc(balance), usdc(U256::from(spent)));
    let ((remaining_usdc, remaining_units), (max_usdc, max_units)) =
        (usdc(remaining), usdc(max_pull));
    Ok(VaultOnchainState {
        address: vault.to_string(),
        factory: factory.to_string(),
        token: chain.usdc_address.to_string(),
        owner: owner.to_string(),
        pending_owner: (!pending.is_zero()).then(|| pending.to_string()),
        paused,
        balance_usdc,
        balance_units,
        policy: VaultPolicyView {
            spender: policy.spender.to_string(),
            destination: policy.destination.to_string(),
            per_tx_limit_usdc: per_tx.0,
            period_limit_usdc: period_limit.0,
            per_tx_limit_units: per_tx.1,
            period_limit_units: period_limit.1,
            period_duration_secs: policy.periodDuration,
            valid_until: (!unlimited).then_some(policy.validUntil),
            is_unlimited_expiry: unlimited,
        },
        period_spent_usdc: spent_usdc,
        period_spent_units: spent_units,
        period_end: period.end,
        remaining_in_period_usdc: remaining_usdc,
        remaining_in_period_units: remaining_units,
        max_pullable_usdc: max_usdc,
        max_pullable_units: max_units,
        role: VaultRole::of(is_owner, is_spender),
        is_owner,
        is_spender,
        is_external_owner: owner_account_index.is_none(),
        owner_account_index,
        block_number: block_number.to_string(),
        block_timestamp,
        connected_at,
    })
}

pub(super) async fn read_onchain_state(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    connected_at: u64,
    active_addr: Address,
    wallet_accounts: &[Account],
) -> Result<VaultOnchainState, SimError> {
    // 연결 전 임의 컨트랙트도 리버트 대신 NOT_KURA_VAULT 로 구분되도록 등록부터 확인한다.
    let factory = verify_vault_registered(at, chain, vault).await?;
    let res = at
        .aggregate3(build_vault_state_calls(chain, factory, vault))
        .await?;
    let head = at.head;
    let accounts = wallet_accounts;
    decode_vault_state(
        chain,
        factory,
        vault,
        head.number,
        head.timestamp,
        connected_at,
        active_addr,
        accounts,
        &res,
    )
}
