// 기준점 키체인 계정 이름. 현재 계정과 구버전(경로 해시) 계정을 함께 다룬다.
use super::codec::decode_v1;
use crate::policy::{DATA_DIR_NAME, LEGACY_DIR_NAME};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// 데이터 폴더명(`.kura`/`.jigap`)과 무관한 논리 파일명 기반 키체인 계정(폴더 전환 우회 차단).
pub(super) fn account(path: &Path) -> String {
    format!("file-head:v2:{}", file_name(path))
}

/// 구버전(v0.8.0)이 기록한 전체 경로 해시 기반 키체인 계정.
pub(super) fn legacy_account_for_path(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    format!("file-head:{}", alloy::primitives::hex::encode(&digest[..16]))
}

/// 현재 경로와 형제 데이터 폴더(`.kura` ↔ `.jigap`)의 구버전 키체인 계정 목록.
pub(super) fn legacy_accounts(path: &Path) -> Vec<String> {
    let mut keys = vec![legacy_account_for_path(path)];
    if let (Some(name), Some(parent)) = (path.file_name(), path.parent()) {
        let sibling_dir = match parent.file_name().and_then(|n| n.to_str()) {
            Some(DATA_DIR_NAME) => Some(LEGACY_DIR_NAME),
            Some(LEGACY_DIR_NAME) => Some(DATA_DIR_NAME),
            _ => None,
        };
        if let (Some(sibling_name), Some(home)) = (sibling_dir, parent.parent()) {
            let sibling_key = legacy_account_for_path(&home.join(sibling_name).join(name));
            if !keys.contains(&sibling_key) {
                keys.push(sibling_key);
            }
        }
    }
    keys
}

/// 남아 있는 구버전 기준점(깨진 형식은 `None`). `Err`는 키체인 오류.
pub(super) fn legacy_heads(path: &Path) -> Result<Vec<Option<Vec<[u8; 32]>>>, ()> {
    let mut found = Vec::new();
    for key in legacy_accounts(path) {
        match crate::secure_store::get(&key) {
            Ok(None) => {}
            Ok(Some(item)) => found.push(decode_v1(&item.bytes)),
            Err(_) => return Err(()),
        }
    }
    Ok(found)
}

/// 구버전 기준점이 공존하면 모두 같을 때만 하나로 본다. 서로 다르면 빈 목록(아무것도 믿지 않음).
pub(super) fn agreed(found: Vec<Option<Vec<[u8; 32]>>>) -> Option<Vec<[u8; 32]>> {
    let mut lists = found.into_iter().map(Option::unwrap_or_default);
    let first = lists.next()?;
    Some(if lists.all(|other| other == first) {
        first
    } else {
        Vec::new()
    })
}
