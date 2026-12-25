// 기준점 형식 선택과 키체인 읽기. 서명된 봉인 기준이 있는 지갑만 K_cp로 인증한 v2를 받아들인다.
use super::codec::{decode_v1, decode_v2, encode_v1, encode_v2};
use super::keys::{account, agreed, file_name, legacy_heads};
use super::{unavailable, Cached};
use crate::checkpoint_key::{self, KeyState};
use crate::policy::WalletOwner;
use crate::seal::anchor::{self, AnchorAuth};
use crate::secure_store::{self, StoreTier};
use std::path::Path;
use std::time::Instant;
use zeroize::Zeroizing;

pub(super) enum Auth {
    V1,
    V2 {
        owner: WalletOwner,
        commit: [u8; 32],
        key: Zeroizing<[u8; 32]>,
    },
    /// 봉인 기준이나 K_cp가 사라졌거나 위조돼 어떤 파일도 믿지 않는다.
    Broken,
}

impl Auth {
    pub(super) fn commit(&self) -> Option<[u8; 32]> {
        match self {
            Self::V2 { commit, .. } => Some(*commit),
            _ => None,
        }
    }

    pub(super) fn encode(&self, path: &Path, digests: &[[u8; 32]]) -> Vec<u8> {
        match self {
            Self::V2 { owner, commit, key } => {
                encode_v2(digests, owner, &file_name(path), commit, key)
            }
            _ => encode_v1(digests),
        }
    }

    pub(super) fn load(&self, path: &Path) -> Cached {
        match self {
            Self::V2 { owner, commit, key } => load_v2(path, owner, commit, key),
            _ => load_v1(path),
        }
    }
}

pub(super) fn auth() -> Result<Auth, String> {
    match anchor::checkpoint_auth() {
        AnchorAuth::KeychainErr => Err(unavailable()),
        AnchorAuth::MissingOrInvalid => Ok(Auth::Broken),
        AnchorAuth::LegacyV1(_) | AnchorAuth::NoWallet => Ok(Auth::V1),
        AnchorAuth::Signed { owner, commit } => {
            match checkpoint_key::load_verified(&owner, &commit) {
                Err(_) => Err(unavailable()),
                Ok(KeyState::Valid(key)) => Ok(Auth::V2 { owner, commit, key }),
                Ok(KeyState::Missing | KeyState::Mismatch) => Ok(Auth::Broken),
            }
        }
    }
}

fn load_v1(path: &Path) -> Cached {
    match secure_store::get(&account(path)) {
        // 형식이 깨진 기준점은 어떤 파일도 받아들이지 않는다.
        Ok(Some(item)) => return Cached::Present(decode_v1(&item.bytes).unwrap_or_default()),
        Err(_) => return Cached::Failed(Instant::now()),
        Ok(None) => {}
    }
    // 신규 v2 기준점이 없으면 구버전 경로 해시 기준점(`.jigap`/`.kura` 양쪽)을 확인해 전환 우회를 막는다.
    match legacy_heads(path) {
        Err(()) => Cached::Failed(Instant::now()),
        Ok(found) => agreed(found).map_or(Cached::Absent, Cached::Present),
    }
}

fn load_v2(path: &Path, owner: &WalletOwner, commit: &[u8; 32], key: &[u8; 32]) -> Cached {
    let acct = account(path);
    match secure_store::get(&acct) {
        Ok(Some(item)) => {
            // 인증되지 않은 기준점(v1·깨짐·MAC 불일치)은 어떤 파일도 받아들이지 않는다.
            let Some(list) = decode_v2(&item.bytes, owner, &file_name(path), commit, key) else {
                return Cached::Present(Vec::new());
            };
            if secure_store::is_protected() && item.tier == StoreTier::Legacy {
                let _ = secure_store::set(&acct, &item.bytes);
            }
            Cached::Present(list)
        }
        Err(_) => Cached::Failed(Instant::now()),
        // 옮기지 못한 구버전 기준점이 남아 있으면 최초 실행으로 보지 않는다.
        Ok(None) => match legacy_heads(path) {
            Err(()) => Cached::Failed(Instant::now()),
            Ok(found) if found.is_empty() => Cached::Absent,
            Ok(_) => Cached::Present(Vec::new()),
        },
    }
}
