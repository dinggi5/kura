mod sellers;
pub(crate) mod store;

pub(crate) use sellers::*;

use crate::chain::active_chain;
use crate::finance::FinancePermit;
#[cfg(test)]
use crate::i18n::tf;
use crate::i18n::ts;
use crate::ipc::PaymentRequest;
use crate::policy::{self, TrustedSeller, WalletOwner, KIND_X402, MAX_TRUSTED_SELLERS};
use crate::seal::change::SealChange;
use crate::seal::gate::{VerifiedPolicy, BLOCKED};
use crate::store::{data_dir, write_json};
use crate::wallet::identity::current_root_owner;
use crate::wallet::protection::VerifiedSigners;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use store::TrustedFileV2;

// 테스트넷에서 승인한 주소가 메인넷 자율 결제에 쓰이지 않도록 체인별로 분리한다.
fn trusted_path_for(chain_id: u64) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(policy::chain_file_name(chain_id, "trusted")))
}

// 손상된 파일을 빈 목록으로 덮어쓰지 않도록 파일이 없을 때만 새로 시작한다.
fn read_trusted_checked_for(chain_id: u64) -> Result<(TrustedFileV2, Option<String>), String> {
    match fs::read_to_string(trusted_path_for(chain_id)?) {
        Ok(text) => {
            let file = store::parse_trusted_file(&text)?;
            Ok((file, store::is_legacy(&text).then_some(text)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((TrustedFileV2::default(), None)),
        Err(e) => Err(e.to_string()),
    }
}

fn verify_trusted_chain(active_chain_id: u64, expected_chain_id: u64) -> Result<(), String> {
    if active_chain_id != expected_chain_id {
        return Err(ts!(
            "설정을 연 뒤 네트워크가 바뀌어 신뢰 주소를 철회하지 않았습니다. 목록을 다시 불러왔으니 확인 후 다시 시도해 주십시오.",
            "The network changed after you opened Settings, so nothing was removed. The list has been refreshed — check it and try again."
        )
        .into());
    }
    Ok(())
}

#[derive(Serialize)]
pub(crate) struct TrustedAddrs {
    pub chain_id: u64,
    pub addrs: Vec<String>,
    /// x402 허용 판매자(origin·수취 주소 쌍).
    pub sellers: Vec<TrustedSeller>,
}

// 승인과 철회가 겹쳐도 철회한 주소가 되살아나지 않도록 직렬화한다.
static TRUSTED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn trusted_guard() -> std::sync::MutexGuard<'static, ()> {
    TRUSTED_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn trust_addr_for_owner(
    chain_id: u64,
    owner: &WalletOwner,
    addr: &str,
) -> Result<(), String> {
    let _guard = trusted_guard();
    let (mut file, legacy) = read_trusted_checked_for(chain_id)?;
    if store::insert_for(&mut file, owner, addr) {
        let path = trusted_path_for(chain_id)?;
        if let Some(raw) = legacy {
            store::backup_legacy(&path, &raw);
        }
        write_json(path, &file)?;
    }
    Ok(())
}

pub(crate) fn is_trusted_for_owner(chain_id: u64, owner: &WalletOwner, addr: &str) -> bool {
    let _guard = trusted_guard();
    read_trusted_checked_for(chain_id)
        .is_ok_and(|(file, _)| store::is_trusted_for(&file, owner, addr))
}

/// 유사 주소 비교용으로 신뢰 주소와 허용 판매자 수취 주소를 합친다.
pub(crate) fn checked_known_addrs(
    chain_id: u64,
    owner: &WalletOwner,
) -> Result<Vec<String>, String> {
    let _guard = trusted_guard();
    let (file, _) = read_trusted_checked_for(chain_id)?;
    let mut out = store::addrs_for(&file, owner)
        .iter()
        .chain(store::sellers_for(&file, owner).iter().map(|s| &s.pay_to))
        .map(|a| policy::normalize_evm_address(a))
        .collect::<Result<Vec<_>, _>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

pub(crate) fn get_trusted_addrs_for_owner(chain_id: u64, owner: &WalletOwner) -> TrustedAddrs {
    let _guard = trusted_guard();
    let (addrs, sellers) = read_trusted_checked_for(chain_id)
        .map(|(file, _)| (store::addrs_for(&file, owner), store::sellers_for(&file, owner)))
        .unwrap_or_default();
    TrustedAddrs {
        chain_id,
        addrs,
        sellers,
    }
}

#[cfg(test)]
pub(crate) fn revoke_trusted_for_owner(
    owner: &WalletOwner,
    to: &str,
    chain_id: u64,
) -> Result<TrustedAddrs, String> {
    let _guard = trusted_guard();
    verify_trusted_chain(active_chain().chain_id, chain_id)?;
    let (mut file, _) = read_trusted_checked_for(chain_id).map_err(|e| {
        tf!(
            "신뢰 주소 목록을 읽지 못해 지우지 못했습니다: {e}",
            "Couldn't read the trusted-address list, so nothing was removed: {e}"
        )
    })?;
    if store::remove_for(&mut file, owner, to) {
        write_json(trusted_path_for(chain_id)?, &file)?;
    }
    Ok(TrustedAddrs {
        chain_id,
        addrs: store::addrs_for(&file, owner),
        sellers: store::sellers_for(&file, owner),
    })
}

pub(crate) fn is_trusted(addr: &str) -> bool {
    current_root_owner()
        .is_ok_and(|owner| is_trusted_for_owner(active_chain().chain_id, &owner, addr))
}

#[tauri::command]
pub(crate) fn is_trusted_addr(to: String) -> bool {
    is_trusted(&to)
}

#[tauri::command]
pub(crate) fn get_trusted_addrs() -> TrustedAddrs {
    match current_root_owner() {
        Ok(owner) => get_trusted_addrs_for_owner(active_chain().chain_id, &owner),
        Err(_) => TrustedAddrs {
            chain_id: active_chain().chain_id,
            addrs: Vec::new(),
            sellers: Vec::new(),
        },
    }
}

fn save_list(
    chain_id: u64,
    owner: &WalletOwner,
    addrs: Vec<String>,
    sellers: Vec<TrustedSeller>,
) -> Result<TrustedAddrs, String> {
    let _guard = trusted_guard();
    let (mut file, legacy) = read_trusted_checked_for(chain_id)?;
    if legacy.is_some() {
        return Err(crate::seal::STALE.into());
    }
    file.by_owner.insert(owner.to_string(), addrs.clone());
    if sellers.is_empty() {
        file.sellers_by_owner.remove(owner.as_str());
    } else {
        file.sellers_by_owner
            .insert(owner.to_string(), sellers.clone());
    }
    write_json(trusted_path_for(chain_id)?, &file)?;
    Ok(TrustedAddrs {
        chain_id,
        addrs,
        sellers,
    })
}

#[tauri::command]
pub(crate) fn remove_trusted_addr(
    addr: String,
    password: Option<String>,
    expected_chain_id: Option<u64>,
) -> Result<TrustedAddrs, String> {
    let permit = crate::finance::wallet_mutation()?;
    let mut change = SealChange::begin(&permit).map_err(|_| BLOCKED)?;
    let owner = current_root_owner()?;
    let chain = change.source().chain_id;
    verify_trusted_chain(active_chain().chain_id, chain)?;
    if expected_chain_id != Some(active_chain().chain_id) || expected_chain_id != Some(chain) {
        return Err(crate::seal::STALE.into());
    }
    let addr = policy::normalize_evm_address(&addr)?;
    let mut list = change.trusted_source()?.to_vec();
    let index = list.binary_search(&addr).map_err(|_| crate::seal::STALE)?;
    list.remove(index);
    change.trusted(chain, &owner, &list)?;
    let sellers = change.trusted_sellers_source()?.to_vec();
    let keys = change.signing_keys(password)?;
    change.commit(&permit, keys.as_ref(), || {
        save_list(chain, &owner, list, sellers)
    })
}

/// 사람이 승인 창에서 허용을 고른 결제가 성공한 다음에만 호출한다.
/// x402는 origin·수취 주소 쌍을, 송금은 받는 주소를 넣는다. 새로 넣었으면 기존 자율 세션을 끝낸다.
/// 실패하면 결제 결과는 유지하고 자율 승인을 중지한다.
pub(crate) fn after_payment_explicit(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    keys: &VerifiedSigners,
    req: &PaymentRequest,
) {
    let update = || -> Result<bool, String> {
        policy.revalidate()?;
        let mut change = SealChange::begin(permit)?;
        let mut addrs = change.trusted_source()?.to_vec();
        let mut sellers = change.trusted_sellers_source()?.to_vec();
        if req.kind == KIND_X402 {
            let seller = request_seller(req)?;
            let Err(index) = sellers.binary_search(&seller) else {
                return Ok(false);
            };
            // 승인 전에 확인했지만 그 사이 목록이 찼으면 넣지 않고 결제 결과만 남긴다.
            if sellers.len() >= MAX_TRUSTED_SELLERS {
                return Ok(false);
            }
            sellers.insert(index, seller);
        } else {
            let addr = policy::normalize_evm_address(&req.to)?;
            let Err(index) = addrs.binary_search(&addr) else {
                return Ok(false);
            };
            addrs.insert(index, addr);
        }
        change.trusted(policy.chain_id, &keys.owner, &addrs)?;
        change.trusted_sellers(policy.chain_id, &keys.owner, &sellers)?;
        change.commit(permit, Some(keys), || {
            save_list(policy.chain_id, &keys.owner, addrs, sellers)
        })?;
        Ok(true)
    };
    match update() {
        Ok(true) => crate::session::clear(),
        Ok(false) => {}
        Err(_) => policy.block_after_write_failure(),
    }
}

#[cfg(test)]
mod tests;
