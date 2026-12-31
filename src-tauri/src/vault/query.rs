// 금고 온체인 상태 조회와 공식 팩토리·토큰 검증, 연결·해제 커맨드.
// 저장된 주소도 매번 팩토리 `isVault` 와 USDC 토큰을 다시 확인한 뒤에만 보여 준다.
use super::abi::IKuraVaultFactory;
use super::intent::{parse_address, parse_salt};
use super::state::{
    build_vault_state_calls, check_factory, check_registered, decode_vault_state,
    read_onchain_state,
};
use super::storage::{self, VaultRecord};
use super::{
    ensure_target, sim_message, verified_accounts, VaultOnchainState, VaultPendingDeploy,
    VaultStatus, CHANGED,
};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::{wallet_mutation, FINANCE_GATE};
use crate::rpc_pool::InFlight;
use crate::seal::gate::{checked_settings, BLOCKED};
use crate::simulate::multicall::{
    call3, decode_call, read_multicall_latest, CallResult, IMulticall3, MULTICALL3_ADDRESS,
};
use crate::simulate::rpc::pinned;
use crate::simulate::SimError;
use crate::wallet::{identity::current_root_owner, Account};
use alloy::primitives::{Address, B256, U256};
use std::sync::LazyLock;

#[cfg(test)]
pub(super) use super::state::verify_factory_and_vault;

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

#[derive(Clone)]
enum LoadedVault {
    Ready(Box<VaultOnchainState>),
    Pending(VaultPendingDeploy),
}

// 같은 화면 조회가 겹치면 한 번만 읽는다. 결과에 영향을 주는 입력은 모두 키에 넣는다.
#[derive(Clone, PartialEq, Eq, Hash)]
struct StatusKey {
    chain_id: u64,
    rpc_url: String,
    policy_epoch: u64,
    vault: Address,
    active: Address,
    deploy_tx: Option<B256>,
    connected_at: u64,
    accounts: Vec<(u32, String)>,
    #[cfg(test)]
    test_dir: Option<std::path::PathBuf>,
}

type StatusFlight = InFlight<StatusKey, Result<LoadedVault, SimError>>;
static STATUS_READS: LazyLock<StatusFlight> = LazyLock::new(InFlight::new);

struct StatusRead<'a> {
    url: &'a str,
    chain: ChainConfig,
    factory: Address,
    vault: Address,
    deploy_tx: Option<B256>,
    connected_at: u64,
    active: Address,
    accounts: &'a [Account],
}

fn block_value<C>(res: &CallResult) -> Result<u64, SimError>
where
    C: alloy::sol_types::SolCall<Return = U256>,
{
    u64::try_from(decode_call::<C>(res)?).map_err(|_| SimError::unavailable("RPC_RESPONSE"))
}

// 서명과 무관한 읽기라 최신 블록 묶음 한 번으로 읽고, 블록 번호·시각으로 노드 응답의 신선도를 확인한다.
async fn read_status(r: StatusRead<'_>) -> Result<LoadedVault, SimError> {
    let mut calls = vec![
        call3(MULTICALL3_ADDRESS, IMulticall3::getBlockNumberCall {}),
        call3(MULTICALL3_ADDRESS, IMulticall3::getCurrentBlockTimestampCall {}),
    ];
    calls.extend(build_vault_state_calls(r.chain, r.factory, r.vault));
    let res = match read_multicall_latest(r.url, r.chain, calls).await {
        Ok(res) => res,
        // 저장된 주소가 금고 인터페이스가 없는 컨트랙트면 묶음이 리버트하므로 등록 여부로 원인을 구분한다.
        Err(err) if err.code == "EXECUTION_FAILED" => {
            let check = vec![
                call3(r.factory, IKuraVaultFactory::usdcCall {}),
                call3(r.factory, IKuraVaultFactory::isVaultCall { vault: r.vault }),
            ];
            let reg = read_multicall_latest(r.url, r.chain, check).await?;
            check_factory(r.chain, &reg[0])?;
            return match check_registered(&reg[1]) {
                Err(not_vault) if r.deploy_tx.is_some() => pending_deploy(&r, not_vault).await,
                Err(not_vault) => Err(not_vault),
                Ok(()) => Err(err),
            };
        }
        Err(err) => return Err(err),
    };
    let number = block_value::<IMulticall3::getBlockNumberCall>(&res[0])?;
    let timestamp = block_value::<IMulticall3::getCurrentBlockTimestampCall>(&res[1])?;
    if number == 0 {
        return Err(SimError::unavailable("RPC_RESPONSE"));
    }
    if timestamp.abs_diff(crate::store::now_secs()) > 120 {
        return Err(SimError::unavailable("STALE_BLOCK"));
    }
    let (chain, vault, accounts) = (r.chain, r.vault, r.accounts);
    let state = &res[2..];
    match decode_vault_state(
        chain, r.factory, vault, number, timestamp, r.connected_at, r.active, accounts, state,
    ) {
        Ok(state) => Ok(LoadedVault::Ready(Box::new(state))),
        Err(err) if err.code == "NOT_KURA_VAULT" && r.deploy_tx.is_some() => {
            pending_deploy(&r, err).await
        }
        Err(err) => Err(err),
    }
}

// 배포 직후 아직 채굴되지 않은 경우에만 고정 블록에서 영수증 상태로 대기·실패를 구분한다.
async fn pending_deploy(r: &StatusRead<'_>, err: SimError) -> Result<LoadedVault, SimError> {
    let (vault, factory, connected_at) = (r.vault, r.factory, r.connected_at);
    let tx = r.deploy_tx.ok_or(err)?;
    pinned(r.url, r.chain, |at| async move {
        if at.has_code(vault).await? {
            return Err(err);
        }
        let failed = at.receipt_status(tx).await? == Some(false);
        Ok(LoadedVault::Pending(VaultPendingDeploy {
            address: vault.to_string(),
            factory: factory.to_string(),
            tx_hash: format!("{tx:#x}"),
            connected_at,
            failed,
        }))
    })
    .await
}

async fn load_state_or_pending(
    url: &str,
    chain: ChainConfig,
    factory: Address,
    record: &VaultRecord,
) -> Result<LoadedVault, String> {
    let vault = record.vault()?;
    let deploy_tx = record.deploy_tx_hash()?;
    let connected_at = record.connected_at;
    let active: Address = crate::wallet::active_account()?
        .address
        .parse()
        .map_err(|_| CHANGED)?;
    let accounts = verified_accounts()?;
    let policy_epoch = FINANCE_GATE.policy_epoch();
    let key = StatusKey {
        chain_id: chain.chain_id,
        rpc_url: url.to_string(),
        policy_epoch,
        vault,
        active,
        deploy_tx,
        connected_at,
        accounts: accounts.iter().map(|a| (a.index, a.address.clone())).collect(),
        #[cfg(test)]
        test_dir: crate::store::test_dir::get(),
    };
    let read = StatusRead {
        url,
        chain,
        factory,
        vault,
        deploy_tx,
        connected_at,
        active,
        accounts: &accounts,
    };
    let loaded = STATUS_READS.run(key, || read_status(read)).await;
    // 다른 호출의 결과를 받았더라도 지금 봉인 세대에서만 보여 준다.
    if FINANCE_GATE.seal_blocked() || FINANCE_GATE.policy_epoch() != policy_epoch {
        return Err(BLOCKED.into());
    }
    loaded.map_err(sim_message)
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
    let target = chain_id.unwrap_or(chain.chain_id);
    ensure_target(settings.chain_id, target, None)?;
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
    let loaded = load_state_or_pending(&rpc_url(&settings, chain), chain, factory, &record).await?;
    ensure_target(checked_settings()?.chain_id, target, None)?;
    match loaded {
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
        let call = IKuraVaultFactory::predictVaultAddressCall { deployer, owner, userSalt: salt };
        let calls = vec![call3(factory, IKuraVaultFactory::usdcCall {}), call3(factory, call)];
        let res = at.aggregate3(calls).await?;
        check_factory(chain, &res[0])?;
        decode_call::<IKuraVaultFactory::predictVaultAddressCall>(&res[1])
    })
    .await
    .map_err(sim_message)?;
    if predicted.is_zero() {
        return Err(sim_message(SimError::mismatch("VAULT_PREDICTION")));
    }
    Ok(predicted.to_string())
}
