pub(crate) mod store;

use crate::chain::active_chain;
use crate::i18n::{tf, ts};
use crate::policy::{self, WalletOwner};
use crate::store::{jigap_dir, write_json};
use crate::wallet::identity::current_root_owner;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use store::TrustedFileV2;

// 테스트넷에서 승인한 주소가 메인넷 자율 결제에 쓰이지 않도록 체인별로 분리한다.
fn trusted_path_for(chain_id: u64) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::chain_file_name(chain_id, "trusted")))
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
            "설정을 연 뒤 네트워크가 바뀌어 신뢰 주소를 철회하지 않았어요. 목록을 다시 불러왔으니 확인 후 다시 시도해 주세요.",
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
}

// 승인과 철회가 겹쳐도 철회한 주소가 되살아나지 않도록 직렬화한다.
static TRUSTED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn trusted_guard() -> std::sync::MutexGuard<'static, ()> {
    TRUSTED_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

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

pub(crate) fn get_trusted_addrs_for_owner(chain_id: u64, owner: &WalletOwner) -> TrustedAddrs {
    let _guard = trusted_guard();
    let addrs = read_trusted_checked_for(chain_id)
        .map(|(file, _)| store::addrs_for(&file, owner))
        .unwrap_or_default();
    TrustedAddrs { chain_id, addrs }
}

pub(crate) fn revoke_trusted_for_owner(
    owner: &WalletOwner,
    to: &str,
    chain_id: u64,
) -> Result<TrustedAddrs, String> {
    let _guard = trusted_guard();
    verify_trusted_chain(active_chain().chain_id, chain_id)?;
    let (mut file, _) = read_trusted_checked_for(chain_id).map_err(|e| {
        tf!(
            "신뢰 주소 목록을 읽지 못해 지우지 못했어요: {e}",
            "Couldn't read the trusted-address list, so nothing was removed: {e}"
        )
    })?;
    if store::remove_for(&mut file, owner, to) {
        write_json(trusted_path_for(chain_id)?, &file)?;
    }
    Ok(TrustedAddrs {
        chain_id,
        addrs: store::addrs_for(&file, owner),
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
        },
    }
}

#[tauri::command]
pub(crate) fn remove_trusted_addr(to: String, chain_id: u64) -> Result<TrustedAddrs, String> {
    let _permit = crate::finance::wallet_mutation()?;
    revoke_trusted_for_owner(&current_root_owner()?, &to, chain_id)
}

#[cfg(test)]
mod tests;
