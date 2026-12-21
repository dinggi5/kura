// 판매자 수취 주소 고정 목록 — 표시용 내역과 따로 두고 키체인 기준점으로 지킨다.
// 내역이 잘리거나 지워져도 출처별로 결제한 수취 주소가 남아 수취 주소 변경을 계속 알아챈다.
use crate::integrity::{self, Check};
use crate::policy::{owner::deserialize_by_owner, WalletOwner};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// 출처 → 수취 주소 → 처음 결제한 기록 id.
type Pins = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinsFile {
    v: u8,
    #[serde(deserialize_with = "deserialize_by_owner")]
    by_owner: BTreeMap<String, Pins>,
}

static PINS_LOCK: Mutex<()> = Mutex::new(());

fn path(chain_id: u64) -> Result<PathBuf, ()> {
    crate::chain::chain_by_id(chain_id).ok_or(())?;
    Ok(crate::store::jigap_dir()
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

/// 기준점과 맞는 목록만 돌려준다. 어긋나거나 읽지 못하면 `Err` 로 확인 불가를 알린다.
fn load(path: &std::path::Path) -> Result<(PinsFile, Check), ()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(()),
    };
    let check = integrity::check(path, bytes.as_deref()).map_err(|_| ())?;
    let file = match (&check, bytes) {
        (Check::Broken, _) => return Ok((PinsFile::default(), check)),
        (_, None) => PinsFile {
            v: 1,
            ..Default::default()
        },
        (_, Some(b)) => serde_json::from_slice(&b).map_err(|_| ())?,
    };
    if !valid(&file) {
        return Err(());
    }
    Ok((file, check))
}

/// `owner` 가 `origin` 에 결제한 수취 주소. 목록이 기준점과 어긋나면 `Err`.
pub(crate) fn known(
    chain_id: u64,
    owner: &WalletOwner,
    origin: &str,
) -> Result<BTreeMap<String, String>, ()> {
    let _g = PINS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (file, check) = load(&path(chain_id)?)?;
    if check == Check::Broken {
        return Err(());
    }
    Ok(file
        .by_owner
        .get(owner.as_str())
        .and_then(|p| p.get(origin))
        .cloned()
        .unwrap_or_default())
}

/// 서명한 결제의 수취 주소를 고정한다. 어긋난 목록은 내용을 믿지 않고 새로 시작한다.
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
    let (mut file, check) = load(&path)?;
    if check == Check::Broken {
        eprintln!("[pins] 고정 목록이 기준점과 달라 새로 시작합니다");
        file = PinsFile {
            v: 1,
            ..Default::default()
        };
    }
    let slot = file
        .by_owner
        .entry(owner.to_string())
        .or_default()
        .entry(origin.into())
        .or_default();
    if slot.contains_key(&to) && check != Check::Broken {
        return Ok(());
    }
    slot.entry(to).or_insert_with(|| id.into());
    let json = serde_json::to_string_pretty(&file).map_err(|_| ())?;
    integrity::commit(
        &path,
        json.as_bytes(),
        || crate::store::write_atomic(&path, json.as_bytes()).map_err(|_| ()),
        |_| (),
    )
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
