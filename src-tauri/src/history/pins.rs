// 판매자 수취 주소 고정 목록 — 표시용 내역과 따로 두고 키체인 기준점으로 지킨다.
// 내역이 잘리거나 지워져도 출처별로 결제한 수취 주소가 남아 수취 주소 변경을 계속 알아챈다.
use crate::integrity::{self, Check, WriteErr};
use crate::policy::{owner::deserialize_by_owner, WalletOwner};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// 출처 → 수취 주소 → 처음 결제한 기록 id.
type Pins = BTreeMap<String, BTreeMap<String, String>>;

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinsFile {
    v: u8,
    /// 목록이 끊긴 뒤 재구성됐으면 true. 이후 확인되지 않은 판매자는 확인 불가로 남긴다.
    #[serde(default, skip_serializing_if = "is_false")]
    incomplete: bool,
    #[serde(deserialize_with = "deserialize_by_owner")]
    by_owner: BTreeMap<String, Pins>,
}

/// 판매자 고정 목록 조회 결과.
pub(crate) struct PinsLookup {
    pub(crate) known: BTreeMap<String, String>,
    /// 이전 목록 손실 이후 이 판매자가 아직 확인되지 않았는지 여부.
    pub(crate) incomplete: bool,
}

static PINS_LOCK: Mutex<()> = Mutex::new(());

fn path(chain_id: u64) -> Result<PathBuf, ()> {
    crate::chain::chain_by_id(chain_id).ok_or(())?;
    Ok(crate::store::data_dir()
        .map_err(|_| ())?
        .join(crate::policy::chain_file_name(chain_id, "pins")))
}

fn valid(file: &PinsFile) -> bool {
    file.v == 1
        && file.by_owner.values().flat_map(|p| p.iter()).all(|(origin, addrs)| {
            super::guard::is_normalized_origin(origin)
                && addrs.keys().all(|a| {
                    crate::policy::normalize_evm_address(a).ok().as_deref() == Some(a.as_str())
                })
        })
}

/// 신규 파일이므로 기준점 없는 파일(`Unanchored`)도 비신뢰(`Broken`과 동일)로 취급한다.
fn untrusted(check: Check) -> bool {
    matches!(check, Check::Broken | Check::Unanchored)
}

/// 고정 목록과 기준점이 함께 지워져도 이미 서명한 x402 내역이 남아 있거나 내역을 못 읽으면 최초 실행으로 보지 않는다.
fn has_prior_pins_or_unreadable(
    chain_id: u64,
    owner: &WalletOwner,
    exclude_id: Option<&str>,
) -> bool {
    let Ok(wallet) = crate::wallet::read_encrypted() else {
        return false;
    };
    if crate::wallet::identity::root_owner_from_encrypted(&wallet)
        .ok()
        .as_ref()
        != Some(owner)
    {
        return false;
    }
    match super::reserved::reserved_by(chain_id, owner) {
        Err(()) => true,
        Ok(rows) => rows.iter().any(|e| {
            exclude_id != Some(e.id.as_str())
                && super::corpus::is_payment(e)
                && super::guard::is_normalized_origin(&e.origin)
                && crate::policy::normalize_evm_address(&e.to).is_ok()
        }),
    }
}

/// 기준점과 맞는 목록만 돌려준다. 읽기 권한이 없거나 기준점과 어긋나면 `untrusted` 로 구분한다.
fn load(
    path: &std::path::Path,
    chain_id: u64,
    owner: &WalletOwner,
    exclude_id: Option<&str>,
) -> Result<(PinsFile, Check, bool), ()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => Some(Ok(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Err(())),
    };
    let check = match &bytes {
        Some(Ok(b)) => integrity::check(path, Some(b)).map_err(|_| ())?,
        None | Some(Err(())) => integrity::check(path, None).map_err(|_| ())?,
    };
    let unreadable = matches!(bytes, Some(Err(())));
    let wiped = check == Check::Fresh
        && bytes.is_none()
        && has_prior_pins_or_unreadable(chain_id, owner, exclude_id);
    if untrusted(check) || unreadable || wiped {
        return Ok((PinsFile::default(), check, true));
    }
    let file = match bytes {
        None => PinsFile {
            v: 1,
            ..Default::default()
        },
        Some(Ok(b)) => serde_json::from_slice(&b).map_err(|_| ())?,
        Some(Err(())) => unreachable!(),
    };
    if !valid(&file) {
        return Err(());
    }
    Ok((file, check, false))
}

/// `owner` 가 `origin` 에 결제한 수취 주소. 목록이 기준점과 어긋나거나 읽지 못하면 `Err`.
pub(crate) fn known(
    chain_id: u64,
    owner: &WalletOwner,
    origin: &str,
) -> Result<PinsLookup, ()> {
    let _g = PINS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (file, _, reset) = load(&path(chain_id)?, chain_id, owner, None)?;
    if reset {
        return Err(());
    }
    let known = file
        .by_owner
        .get(owner.as_str())
        .and_then(|p| p.get(origin))
        .cloned()
        .unwrap_or_default();
    let incomplete = file.incomplete && known.is_empty();
    Ok(PinsLookup { known, incomplete })
}

/// 서명한 결제의 수취 주소를 고정한다.
/// 기준점과 어긋난 목록은 내용을 믿지 않고 남아 있는 내역으로 복원하되, 확인되지 않은 판매자를 위해 `incomplete` 를 남긴다.
pub(crate) fn remember(
    chain_id: u64,
    owner: &WalletOwner,
    origin: &str,
    to: &str,
    id: &str,
) -> Result<(), ()> {
    let to = crate::policy::normalize_evm_address(to).map_err(|_| ())?;
    if !super::guard::is_normalized_origin(origin) || id.is_empty() {
        return Err(());
    }
    let _g = PINS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = path(chain_id)?;
    // 방금 내역에 남긴 현재 결제는 사전 삭제 흔적으로 오인하지 않도록 제외한다.
    let (mut file, _, reset) = load(&path, chain_id, owner, Some(id))?;
    if reset {
        eprintln!("[pins] 고정 목록이 기준점과 달라 내역에서 복원해 새로 시작합니다");
        let restored = super::reserved::signed_pins(chain_id, owner);
        let mut by_owner = BTreeMap::new();
        if !restored.is_empty() {
            by_owner.insert(owner.to_string(), restored);
        }
        file = PinsFile {
            v: 1,
            incomplete: true,
            by_owner,
        };
    }
    let slot = file
        .by_owner
        .entry(owner.to_string())
        .or_default()
        .entry(origin.into())
        .or_default();
    if slot.contains_key(&to) && !reset {
        return Ok(());
    }
    slot.entry(to).or_insert_with(|| id.into());
    let json = serde_json::to_string_pretty(&file).map_err(|_| ())?;
    // 기준점을 좁히기 전에 디스크까지 내려 전원 장애 뒤 거짓 «변조» 를 막는다.
    let write = || match crate::store::write_atomic_durable(&path, json.as_bytes()) {
        Ok(()) => Ok(()),
        Err(crate::store::DurableError::NotWritten(_)) => Err(WriteErr::NotWritten(())),
        Err(crate::store::DurableError::NotDurable(_)) => Err(WriteErr::Uncertain(())),
    };
    if reset {
        // 비신뢰·위조 파일의 해시는 넓힌 기준점에 끼우지 않는다.
        integrity::commit_replace(&path, json.as_bytes(), write, |_| ())
    } else {
        integrity::commit(&path, json.as_bytes(), write, |_| ())
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
