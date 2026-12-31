// 서명 없는 봉인 기준을 서명된 기준으로 올릴 때 v1 기준점을 v2로 옮긴다.
use super::codec::{decode_v1, decode_v2, encode_v2};
use super::keys::{account, agreed, file_name, legacy_accounts, legacy_heads};
use super::{digest, drop_cache, put_cache, Cached};
use crate::policy::WalletOwner;
use crate::secure_store;
use std::path::Path;

/// 디스크 파일과 맞는 v1 기준점만 옮긴다. 파일이 없거나 v1과 어긋나면 그대로 두어 기존 손상 감지가 유지된다.
pub(crate) fn migrate_legacy_heads(owner: &WalletOwner, commit: &[u8; 32], key: &[u8; 32]) {
    let Ok(dir) = crate::store::data_dir() else {
        return;
    };
    for chain_id in crate::policy::SUPPORTED_CHAIN_IDS {
        for stem in ["spend", "agent_spend", "pins"] {
            let path = dir.join(crate::policy::chain_file_name(chain_id, stem));
            migrate_one(&path, owner, commit, key);
        }
    }
    migrate_one(&crate::policy::worker::worker_rules_path(&dir), owner, commit, key);
}

fn migrate_one(path: &Path, owner: &WalletOwner, commit: &[u8; 32], key: &[u8; 32]) {
    let acct = account(path);
    let name = file_name(path);
    let list = match secure_store::get(&acct) {
        Err(_) => return,
        Ok(Some(item)) => {
            if decode_v2(&item.bytes, owner, &name, commit, key).is_some() {
                return;
            }
            decode_v1(&item.bytes)
        }
        Ok(None) => match legacy_heads(path) {
            Ok(found) => agreed(found),
            Err(()) => return,
        },
    };
    let (Some(list), Ok(bytes)) = (list, std::fs::read(path)) else {
        return;
    };
    let current = digest(&bytes);
    if !list.contains(&current) {
        return;
    }
    if secure_store::set(&acct, &encode_v2(&[current], owner, &name, commit, key)).is_ok() {
        for legacy in legacy_accounts(path) {
            let _ = secure_store::delete(&legacy);
        }
        drop_cache(path, false);
        put_cache(path, Some(*commit), Cached::Present(vec![current]));
    } else {
        drop_cache(path, false);
    }
}
