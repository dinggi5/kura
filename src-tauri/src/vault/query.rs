// 금고 온체인 상태 조회와 공식 팩토리·토큰 검증, 연결·해제 커맨드.
// 저장된 주소도 매번 팩토리 `isVault` 와 USDC 토큰을 다시 확인한 뒤에만 보여 준다.
use super::abi::{IKuraVault, IKuraVaultFactory};
use super::intent::{parse_address, parse_salt};
use super::storage::{self, VaultRecord};
use super::{
    ensure_target, sim_message, units_text, verified_accounts, VaultOnchainState,
    VaultPendingDeploy, VaultPolicyView, VaultRole, VaultStatus, CHANGED,
};
use crate::chain::{active_chain, ChainConfig, IERC20};
use crate::finance::{wallet_mutation, FINANCE_GATE};
use crate::seal::gate::{checked_settings, BLOCKED};
use crate::simulate::rpc::{pinned, Snapshot};
use crate::simulate::SimError;
use crate::wallet::{identity::current_root_owner, Account};
use alloy::primitives::{Address, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;

pub(super) async fn view<C: SolCall>(
    at: &Snapshot,
    to: Address,
    call: C,
) -> Result<C::Return, SimError> {
    let tx = TransactionRequest::default()
        .to(to)
        .input(call.abi_encode().into());
    let out = at.call(&tx).await?;
    C::abi_decode_returns_validate(&out).map_err(|_| SimError::mismatch("ABI_DECODE"))
}

pub(super) async fn verify_factory(
    at: &Snapshot,
    chain: ChainConfig,
    factory: Address,
) -> Result<(), SimError> {
    let (has_code, usdc) = tokio::join!(
        at.has_code(factory),
        view(at, factory, IKuraVaultFactory::usdcCall {}),
    );
    if !has_code? || usdc? != chain.usdc_address {
        return Err(SimError::mismatch("FACTORY_MISMATCH"));
    }
    Ok(())
}

async fn verify_vault_registered(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
) -> Result<Address, SimError> {
    let factory = chain
        .vault_factory
        .ok_or(SimError::failed("VAULT_UNAVAILABLE"))?;
    let (f_code, f_usdc, v_code, registered) = tokio::join!(
        at.has_code(factory),
        view(at, factory, IKuraVaultFactory::usdcCall {}),
        at.has_code(vault),
        view(at, factory, IKuraVaultFactory::isVaultCall { vault }),
    );
    if !f_code? || f_usdc? != chain.usdc_address {
        return Err(SimError::mismatch("FACTORY_MISMATCH"));
    }
    if !v_code? || !registered? {
        return Err(SimError::mismatch("NOT_KURA_VAULT"));
    }
    Ok(factory)
}

#[cfg(test)]
pub(super) async fn verify_factory_and_vault(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
) -> Result<Address, SimError> {
    let factory = verify_vault_registered(at, chain, vault).await?;
    if view(at, vault, IKuraVault::tokenCall {}).await? != chain.usdc_address {
        return Err(SimError::mismatch("VAULT_TOKEN_MISMATCH"));
    }
    Ok(factory)
}

pub(super) async fn vault_owner(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
) -> Result<Address, SimError> {
    verify_vault_registered(at, chain, vault).await?;
    let (token, owner) = tokio::join!(
        view(at, vault, IKuraVault::tokenCall {}),
        view(at, vault, IKuraVault::ownerCall {}),
    );
    if token? != chain.usdc_address {
        return Err(SimError::mismatch("VAULT_TOKEN_MISMATCH"));
    }
    owner
}

pub(super) async fn owned_by(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    from: Address,
) -> Result<Address, SimError> {
    let owner = vault_owner(at, chain, vault).await?;
    if owner != from {
        return Err(SimError::failed("NOT_OWNER"));
    }
    Ok(owner)
}

fn account_index(accounts: &[Account], address: Address) -> Option<u32> {
    accounts
        .iter()
        .find(|a| a.address.parse::<Address>().ok() == Some(address))
        .map(|a| a.index)
}

pub(super) async fn read_onchain_state(
    at: &Snapshot,
    chain: ChainConfig,
    vault: Address,
    connected_at: u64,
    active_addr: Address,
    wallet_accounts: &[Account],
) -> Result<VaultOnchainState, SimError> {
    let factory = verify_vault_registered(at, chain, vault).await?;
    let (token, owner, pending, paused, policy, period, spent, remaining, max_pull, balance) = tokio::join!(
        view(at, vault, IKuraVault::tokenCall {}),
        view(at, vault, IKuraVault::ownerCall {}),
        view(at, vault, IKuraVault::pendingOwnerCall {}),
        view(at, vault, IKuraVault::pausedCall {}),
        view(at, vault, IKuraVault::policyCall {}),
        view(at, vault, IKuraVault::periodStateCall {}),
        view(at, vault, IKuraVault::currentPeriodSpentCall {}),
        view(at, vault, IKuraVault::remainingInPeriodCall {}),
        view(at, vault, IKuraVault::maxPullableCall {}),
        view(at, chain.usdc_address, IERC20::balanceOfCall { owner: vault }),
    );
    if token? != chain.usdc_address {
        return Err(SimError::mismatch("VAULT_TOKEN_MISMATCH"));
    }
    let (owner, pending, paused, policy, period, spent, remaining, max_pull, balance) = (
        owner?, pending?, paused?, policy?, period?, spent?, remaining?, max_pull?, balance?,
    );
    let dec = chain.usdc_decimals;
    let usdc = |v: U256| (units_text(v, dec), v.to_string());
    let owner_account_index = account_index(wallet_accounts, owner);
    let (is_owner, is_spender) = (active_addr == owner, active_addr == policy.spender);
    let unlimited = policy.validUntil == u64::MAX;
    let (per_tx, period_limit) = (usdc(U256::from(policy.perTxLimit)), usdc(U256::from(policy.periodLimit)));
    let ((balance_usdc, balance_units), (spent_usdc, spent_units)) = (usdc(balance), usdc(U256::from(spent)));
    let ((remaining_usdc, remaining_units), (max_usdc, max_units)) = (usdc(remaining), usdc(max_pull));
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
        block_number: at.head.number.to_string(),
        block_timestamp: at.head.timestamp,
        connected_at,
    })
}

pub(super) fn rpc_url(settings: &crate::settings::Settings, chain: ChainConfig) -> String {
    crate::policy::pick_rpc(settings.rpc_url.trim(), false, chain.default_rpc)
}

fn status(
    chain: ChainConfig,
    vault: Option<VaultOnchainState>,
    pending_deploy: Option<VaultPendingDeploy>,
) -> VaultStatus {
    VaultStatus {
        connected: vault.is_some() || pending_deploy.is_some(),
        chain_id: chain.chain_id,
        factory_available: chain.vault_factory.is_some(),
        factory_address: chain.vault_factory.map(|f| f.to_string()),
        vault,
        pending_deploy,
    }
}

enum LoadedVault {
    Ready(Box<VaultOnchainState>),
    Pending(VaultPendingDeploy),
}

async fn load_state_or_pending(
    url: &str,
    chain: ChainConfig,
    record: &VaultRecord,
) -> Result<LoadedVault, String> {
    let vault = record.vault()?;
    let factory = record.factory()?;
    let deploy_tx = record.deploy_tx_hash()?;
    let connected_at = record.connected_at;
    let active: Address = crate::wallet::active_account()?
        .address
        .parse()
        .map_err(|_| CHANGED)?;
    let accounts = verified_accounts()?;
    pinned(url, chain, |at| {
        let accounts = &accounts;
        async move {
            match read_onchain_state(&at, chain, vault, connected_at, active, accounts).await {
                Ok(state) => Ok(LoadedVault::Ready(Box::new(state))),
                Err(err) if err.code == "NOT_KURA_VAULT" && deploy_tx.is_some() => {
                    // 배포 직후 아직 채굴되지 않은 경우에만 영수증 상태로 대기·실패를 구분한다.
                    if at.has_code(vault).await? {
                        return Err(err);
                    }
                    let tx = deploy_tx.unwrap();
                    let failed = at.receipt_status(tx).await? == Some(false);
                    Ok(LoadedVault::Pending(VaultPendingDeploy {
                        address: vault.to_string(),
                        factory: factory.to_string(),
                        tx_hash: format!("{tx:#x}"),
                        connected_at,
                        failed,
                    }))
                }
                Err(err) => Err(err),
            }
        }
    })
    .await
    .map_err(sim_message)
}

async fn load_state(
    url: &str,
    chain: ChainConfig,
    vault: Address,
    connected_at: u64,
) -> Result<VaultOnchainState, String> {
    let active: Address = crate::wallet::active_account()?
        .address
        .parse()
        .map_err(|_| CHANGED)?;
    let accounts = verified_accounts()?;
    pinned(url, chain, |at| {
        let accounts = &accounts;
        async move { read_onchain_state(&at, chain, vault, connected_at, active, accounts).await }
    })
    .await
    .map_err(sim_message)
}

/// 연결 기록이 없으면 RPC 를 부르지 않고 미연결 상태를 돌려준다.
#[tauri::command]
pub(crate) async fn get_vault_status(chain_id: Option<u64>) -> Result<VaultStatus, String> {
    if FINANCE_GATE.seal_blocked() {
        return Err(BLOCKED.into());
    }
    let settings = checked_settings()?;
    let chain = active_chain();
    ensure_target(settings.chain_id, chain_id.unwrap_or(chain.chain_id), None)?;
    let owner = current_root_owner()?;
    let Some(record) = storage::load_record(&owner, chain.chain_id)? else {
        return Ok(status(chain, None, None));
    };
    let factory = chain
        .vault_factory
        .ok_or_else(|| sim_message(SimError::failed("VAULT_UNAVAILABLE")))?;
    if factory != record.factory()? {
        return Err(sim_message(SimError::mismatch("FACTORY_MISMATCH")));
    }
    match load_state_or_pending(&rpc_url(&settings, chain), chain, &record).await? {
        LoadedVault::Ready(state) => {
            if record.deploy_tx.is_some() {
                let _ = storage::clear_deploy_tx(&owner, chain.chain_id, record.vault()?);
            }
            Ok(status(chain, Some(*state), None))
        }
        LoadedVault::Pending(pending) => Ok(status(chain, None, Some(pending))),
    }
}

#[tauri::command]
pub(crate) async fn connect_vault(vault_address: String, chain_id: u64) -> Result<VaultStatus, String> {
    let _permit = wallet_mutation()?;
    let settings = checked_settings()?;
    ensure_target(settings.chain_id, chain_id, None)?;
    let chain = active_chain();
    let factory = chain
        .vault_factory
        .ok_or_else(|| sim_message(SimError::failed("VAULT_UNAVAILABLE")))?;
    let vault = parse_address(&vault_address).map_err(sim_message)?;
    let owner = current_root_owner()?;
    let now = crate::store::now_secs();
    let state = load_state(&rpc_url(&settings, chain), chain, vault, now).await?;
    ensure_target(checked_settings()?.chain_id, chain_id, None)?;
    if current_root_owner()? != owner {
        return Err(CHANGED.into());
    }
    storage::save_record(&owner, chain_id, VaultRecord::new(vault, factory, now))?;
    Ok(status(chain, Some(state), None))
}

#[tauri::command]
pub(crate) async fn disconnect_vault(chain_id: u64) -> Result<VaultStatus, String> {
    let _permit = wallet_mutation()?;
    let settings = checked_settings()?;
    ensure_target(settings.chain_id, chain_id, None)?;
    storage::remove_record(&current_root_owner()?, chain_id)?;
    Ok(status(active_chain(), None, None))
}

/// 현재 계정이 `createVault` 를 보낼 때 만들어질 금고 주소를 미리 계산한다.
#[tauri::command]
pub(crate) async fn predict_vault_address(
    owner: String,
    salt: String,
    chain_id: u64,
    account: u32,
) -> Result<String, String> {
    let settings = checked_settings()?;
    ensure_target(settings.chain_id, chain_id, Some(account))?;
    let chain = active_chain();
    let factory = chain
        .vault_factory
        .ok_or_else(|| sim_message(SimError::failed("VAULT_UNAVAILABLE")))?;
    let deployer: Address = crate::wallet::active_account()?
        .address
        .parse()
        .map_err(|_| CHANGED)?;
    let owner = parse_address(&owner).map_err(sim_message)?;
    let salt = parse_salt(&salt).map_err(sim_message)?;
    let predicted = pinned(&rpc_url(&settings, chain), chain, |at| async move {
        verify_factory(&at, chain, factory).await?;
        let call = IKuraVaultFactory::predictVaultAddressCall { deployer, owner, userSalt: salt };
        view(&at, factory, call).await
    })
    .await
    .map_err(sim_message)?;
    if predicted.is_zero() {
        return Err(sim_message(SimError::mismatch("VAULT_PREDICTION")));
    }
    Ok(predicted.to_string())
}
