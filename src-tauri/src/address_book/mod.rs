// 주소록 — 받는 주소에 붙이는 이름표. 결제 허용 여부는 봉인된 신뢰 주소만 보고, 이 파일은 표시에만 쓴다.

use crate::i18n::ts;
use crate::policy::{self, owner::deserialize_by_owner, WalletOwner};
use crate::store::{jigap_dir, write_json};
use crate::wallet::identity::current_root_owner;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

pub(crate) const NAME_MAX_CHARS: usize = 24;
// 앱 밖에서 부풀린 파일이 화면을 막지 않도록 지갑당 이름 개수를 묶는다.
const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddressBookFile {
    v: u8,
    #[serde(deserialize_with = "deserialize_by_owner")]
    by_owner: BTreeMap<String, BTreeMap<String, String>>,
}

impl Default for AddressBookFile {
    fn default() -> Self {
        Self {
            v: 1,
            by_owner: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct AddressBook {
    pub names: BTreeMap<String, String>,
}

pub(crate) fn clean_name(raw: &str) -> String {
    policy::sanitize_display_label(raw.trim(), NAME_MAX_CHARS)
        .trim()
        .to_string()
}

// 앱 밖에서 고친 값도 화면에 닿기 전에 같은 규칙으로 걸러 낸다.
fn parse(raw: &str) -> Result<AddressBookFile, String> {
    let mut file: AddressBookFile = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if file.v != 1 {
        return Err(ts!(
            "지원하지 않는 주소록 파일 버전입니다.",
            "Unsupported address book file version."
        )
        .into());
    }
    for names in file.by_owner.values_mut() {
        let cleaned = std::mem::take(names)
            .into_iter()
            .filter_map(|(addr, name)| {
                let addr = policy::normalize_evm_address(&addr).ok()?;
                let name = clean_name(&name);
                (!name.is_empty()).then_some((addr, name))
            })
            .take(MAX_ENTRIES)
            .collect();
        *names = cleaned;
    }
    Ok(file)
}

fn book_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("address_book.json"))
}

// 손상된 파일을 빈 주소록으로 덮어쓰지 않도록 파일이 없을 때만 새로 시작한다.
fn read_checked() -> Result<AddressBookFile, String> {
    match fs::read_to_string(book_path()?) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AddressBookFile::default()),
        Err(e) => Err(e.to_string()),
    }
}

// 이름표는 결제 판단에 쓰지 않으므로, 손상된 파일은 옆으로 옮겨 두고 새로 시작해 저장이 막히지 않게 한다.
fn set_aside_broken() -> Result<AddressBookFile, String> {
    let path = book_path()?;
    let aside = path.with_file_name(format!(
        "address_book.broken-{}.json",
        crate::store::now_secs()
    ));
    fs::rename(&path, aside).map_err(|_| {
        ts!(
            "주소록 파일을 읽지 못해 저장하지 않았습니다.",
            "Couldn't read the address book file, so nothing was saved."
        )
        .to_string()
    })?;
    Ok(AddressBookFile::default())
}

static BOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn book_guard() -> std::sync::MutexGuard<'static, ()> {
    BOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn names_of(file: &AddressBookFile, owner: &WalletOwner) -> BTreeMap<String, String> {
    file.by_owner
        .get(owner.as_str())
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn book_for_owner(owner: &WalletOwner) -> AddressBook {
    let _guard = book_guard();
    AddressBook {
        names: read_checked()
            .map(|file| names_of(&file, owner))
            .unwrap_or_default(),
    }
}

pub(crate) fn set_name_for_owner(
    owner: &WalletOwner,
    addr: &str,
    name: &str,
) -> Result<AddressBook, String> {
    let addr = policy::normalize_evm_address(addr)?;
    let name = clean_name(name);
    let _guard = book_guard();
    let mut file = match fs::read_to_string(book_path()?) {
        Ok(text) => match parse(&text) {
            Ok(file) => file,
            Err(_) => set_aside_broken()?,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AddressBookFile::default(),
        Err(_) => {
            return Err(ts!(
                "주소록 파일을 읽지 못해 저장하지 않았습니다.",
                "Couldn't read the address book file, so nothing was saved."
            )
            .into())
        }
    };
    let mut names = names_of(&file, owner);
    if name.is_empty() {
        names.remove(&addr);
    } else {
        if !names.contains_key(&addr) && names.len() >= MAX_ENTRIES {
            return Err(ts!("주소록이 가득 찼습니다.", "The address book is full.").into());
        }
        names.insert(addr, name);
    }
    if names.is_empty() {
        file.by_owner.remove(owner.as_str());
    } else {
        file.by_owner.insert(owner.to_string(), names);
    }
    write_json(book_path()?, &file)?;
    Ok(AddressBook {
        names: names_of(&file, owner),
    })
}

#[tauri::command]
pub(crate) fn get_address_book() -> AddressBook {
    match current_root_owner() {
        Ok(owner) => book_for_owner(&owner),
        Err(_) => AddressBook {
            names: BTreeMap::new(),
        },
    }
}

#[tauri::command]
pub(crate) fn set_address_name(addr: String, name: String) -> Result<AddressBook, String> {
    set_name_for_owner(&current_root_owner()?, &addr, &name)
}

#[cfg(test)]
mod tests;
