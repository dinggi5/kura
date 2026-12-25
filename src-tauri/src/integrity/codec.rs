// 기준점 직렬화. v1은 다이제스트만 담고, v2는 지갑별 K_cp로 인증해 다른 프로세스의 위조·이식을 막는다.
use crate::checkpoint_key::{ct_eq, hmac_sha256};
use crate::policy::WalletOwner;

pub(super) const HEAD_V1: u8 = 1;
pub(super) const HEAD_V2: u8 = 2;
/// 쓰기 중에는 «이전 또는 새 내용» 두 개까지만 허용한다.
pub(super) const MAX_DIGESTS: usize = 2;

const MAC_DOMAIN: &[u8] = b"Kura/file-head/v2\0";

fn digests_of(rest: &[u8]) -> Vec<[u8; 32]> {
    rest.chunks_exact(32)
        .map(|c| c.try_into().expect("32바이트 조각"))
        .collect()
}

fn count_ok(n: u8) -> bool {
    (1..=MAX_DIGESTS).contains(&(n as usize))
}

pub(super) fn encode_v1(digests: &[[u8; 32]]) -> Vec<u8> {
    let mut out = vec![HEAD_V1, digests.len() as u8];
    for d in digests {
        out.extend_from_slice(d);
    }
    out
}

pub(super) fn decode_v1(raw: &[u8]) -> Option<Vec<[u8; 32]>> {
    let (&[v, n], rest) = raw.split_first_chunk::<2>()?;
    if v != HEAD_V1 || !count_ok(n) || rest.len() != n as usize * 32 {
        return None;
    }
    Some(digests_of(rest))
}

// 소유자와 논리 파일명을 MAC에 묶어 다른 지갑·다른 파일의 기준점을 옮겨 붙이지 못하게 한다.
fn mac(owner: &WalletOwner, logical_name: &str, payload: &[u8], key: &[u8; 32]) -> [u8; 32] {
    let mut msg = Vec::with_capacity(MAC_DOMAIN.len() + 20 + logical_name.len() + 1 + payload.len());
    msg.extend_from_slice(MAC_DOMAIN);
    msg.extend_from_slice(&owner.as_bytes20());
    msg.extend_from_slice(logical_name.as_bytes());
    msg.push(0);
    msg.extend_from_slice(payload);
    hmac_sha256(key, &msg)
}

pub(super) fn encode_v2(
    digests: &[[u8; 32]],
    owner: &WalletOwner,
    logical_name: &str,
    commit: &[u8; 32],
    key: &[u8; 32],
) -> Vec<u8> {
    let mut out = vec![HEAD_V2, digests.len() as u8];
    for d in digests {
        out.extend_from_slice(d);
    }
    out.extend_from_slice(commit);
    let tag = mac(owner, logical_name, &out, key);
    out.extend_from_slice(&tag);
    out
}

pub(super) fn decode_v2(
    raw: &[u8],
    owner: &WalletOwner,
    logical_name: &str,
    expected_commit: &[u8; 32],
    key: &[u8; 32],
) -> Option<Vec<[u8; 32]>> {
    let (&[v, n], _) = raw.split_first_chunk::<2>()?;
    if v != HEAD_V2 || !count_ok(n) || raw.len() != 2 + n as usize * 32 + 32 + 32 {
        return None;
    }
    let (payload, tag) = raw.split_at(raw.len() - 32);
    let commit: &[u8; 32] = payload[payload.len() - 32..].try_into().ok()?;
    let tag: &[u8; 32] = tag.try_into().ok()?;
    let commit_ok = ct_eq(commit, expected_commit);
    let mac_ok = ct_eq(tag, &mac(owner, logical_name, payload, key));
    if !(commit_ok & mac_ok) {
        return None;
    }
    Some(digests_of(&payload[2..payload.len() - 32]))
}
