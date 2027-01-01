// 연결한 금고 주소를 지갑 소유자·체인별로 `vault.json` 에 0600 원자 저장한다.
// 손상된 파일은 빈 상태로 덮어쓰지 않고 오류로 멈춰 다른 금고로 바뀌는 일을 막는다.
use crate::i18n::ts;
use crate::policy::WalletOwner;
use crate::store::{data_dir, write_atomic};
use alloy::primitives::{Address, B256};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

pub(super) const VAULT_FILE_VERSION: u8 = 1;
pub(super) const MAX_VAULT_FILE_BYTES: usize = 64 * 1024;

static VAULT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct VaultRecord {
    pub address: String,
    pub factory: String,
    pub connected_at: u64,
    /// `createVault` 직후 채굴 대기 중인 배포 tx 해시(온체인 확정 시 제거).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy_tx: Option<String>,
}

impl VaultRecord {
    pub(super) fn new(address: Address, factory: Address, connected_at: u64) -> Self {
        Self {
            address: format!("{address:#x}"),
            factory: format!("{factory:#x}"),
            connected_at,
            deploy_tx: None,
        }
    }

    pub(super) fn new_pending(
        address: Address,
        factory: Address,
        connected_at: u64,
        deploy_tx: B256,
    ) -> Self {
        Self {
            deploy_tx: Some(format!("{deploy_tx:#x}")),
            ..Self::new(address, factory, connected_at)
        }
    }

    pub(super) fn vault(&self) -> Result<Address, String> {
        canonical_address(&self.address).ok_or_else(damaged)
    }

    pub(super) fn factory(&self) -> Result<Address, String> {
        canonical_address(&self.factory).ok_or_else(damaged)
    }

    pub(super) fn deploy_tx_hash(&self) -> Result<Option<B256>, String> {
        match self.deploy_tx.as_deref() {
            None => Ok(None),
            Some(raw) => canonical_b256(raw).map(Some).ok_or_else(damaged),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct VaultFile {
    pub v: u8,
    #[serde(deserialize_with = "unique_map")]
    pub by_owner: BTreeMap<String, Chains>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Default)]
#[serde(transparent)]
pub(super) struct Chains(#[serde(deserialize_with = "unique_map")] BTreeMap<String, VaultRecord>);

impl VaultFile {
    fn empty() -> Self {
        Self {
            v: VAULT_FILE_VERSION,
            by_owner: BTreeMap::new(),
        }
    }
}

fn damaged() -> String {
    ts!(
        "금고 연결 정보를 읽지 못했습니다.",
        "Couldn't read the vault connection data."
    )
    .into()
}

// 같은 키가 두 번 나오면 뒤 값이 앞 값을 조용히 덮어쓰지 않도록 거부한다.
fn unique_map<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    use serde::de::{Error, MapAccess, Visitor};
    struct Unique<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Unique<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with unique keys")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((k, v)) = map.next_entry::<String, T>()? {
                if out.insert(k, v).is_some() {
                    return Err(A::Error::custom("duplicate key"));
                }
            }
            Ok(out)
        }
    }
    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

/// 소문자 0x 표기이고 0 주소가 아닐 때만 받아 같은 주소의 다른 표기가 중복 키로 들어오지 않게 한다.
fn canonical_address(raw: &str) -> Option<Address> {
    let address: Address = raw.parse().ok()?;
    (!address.is_zero() && format!("{address:#x}") == raw).then_some(address)
}

fn canonical_b256(raw: &str) -> Option<B256> {
    let hash: B256 = raw.parse().ok()?;
    (!hash.is_zero() && format!("{hash:#x}") == raw).then_some(hash)
}

fn validate(file: &VaultFile) -> Result<(), String> {
    if file.v != VAULT_FILE_VERSION {
        return Err(damaged());
    }
    for (owner, chains) in &file.by_owner {
        if WalletOwner::parse(owner).map_err(|_| damaged())?.as_str() != owner {
            return Err(damaged());
        }
        for (chain, record) in &chains.0 {
            let id: u64 = chain.parse().map_err(|_| damaged())?;
            if id.to_string() != *chain || crate::chain::chain_by_id(id).is_none() {
                return Err(damaged());
            }
            record.vault()?;
            record.factory()?;
            record.deploy_tx_hash()?;
        }
    }
    Ok(())
}

fn path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("vault.json"))
}

fn guard() -> MutexGuard<'static, ()> {
    VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn open_regular(path: &PathBuf) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path)
}

fn read_file_locked(_guard: &MutexGuard<'static, ()>) -> Result<VaultFile, String> {
    let path = path()?;
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(VaultFile::empty()),
        Err(_) => return Err(damaged()),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_VAULT_FILE_BYTES as u64 {
        return Err(damaged());
    }
    let file = open_regular(&path).map_err(|_| damaged())?;
    if !file.metadata().map_err(|_| damaged())?.is_file() {
        return Err(damaged());
    }
    let mut bytes = Vec::new();
    file.take(MAX_VAULT_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| damaged())?;
    if bytes.len() > MAX_VAULT_FILE_BYTES {
        return Err(damaged());
    }
    let parsed: VaultFile = serde_json::from_slice(&bytes).map_err(|_| damaged())?;
    validate(&parsed)?;
    Ok(parsed)
}

fn write_locked(_guard: &MutexGuard<'static, ()>, file: &VaultFile) -> Result<(), String> {
    validate(file)?;
    let bytes = serde_json::to_vec_pretty(file).map_err(|_| damaged())?;
    if bytes.len() > MAX_VAULT_FILE_BYTES {
        return Err(damaged());
    }
    write_atomic(&path()?, &bytes)
}

pub(super) fn load_record(
    owner: &WalletOwner,
    chain_id: u64,
) -> Result<Option<VaultRecord>, String> {
    let g = guard();
    let file = read_file_locked(&g)?;
    Ok(file
        .by_owner
        .get(owner.as_str())
        .and_then(|c| c.0.get(&chain_id.to_string()))
        .cloned())
}

/// 유사 주소 비교에 쓰는 연결된 금고 주소.
pub(crate) fn connected_address(
    owner: &WalletOwner,
    chain_id: u64,
) -> Result<Option<String>, String> {
    Ok(load_record(owner, chain_id)?.map(|r| r.address))
}

fn update(
    owner: &WalletOwner,
    apply: impl FnOnce(&mut BTreeMap<String, VaultRecord>) -> bool,
) -> Result<bool, String> {
    let g = guard();
    let mut file = read_file_locked(&g)?;
    let chains = file.by_owner.entry(owner.as_str().to_string()).or_default();
    let changed = apply(&mut chains.0);
    if chains.0.is_empty() {
        file.by_owner.remove(owner.as_str());
    }
    if changed {
        write_locked(&g, &file)?;
    }
    Ok(changed)
}

pub(super) fn save_record(
    owner: &WalletOwner,
    chain_id: u64,
    record: VaultRecord,
) -> Result<(), String> {
    update(owner, |c| {
        c.insert(chain_id.to_string(), record);
        true
    })
    .map(|_| ())
}

/// 이미 연결한 금고가 있으면 덮어쓰지 않고 false 를 돌려준다.
pub(super) fn save_if_empty(
    owner: &WalletOwner,
    chain_id: u64,
    record: VaultRecord,
) -> Result<bool, String> {
    update(owner, |c| {
        let key = chain_id.to_string();
        if c.contains_key(&key) {
            return false;
        }
        c.insert(key, record);
        true
    })
}

pub(super) fn clear_deploy_tx(
    owner: &WalletOwner,
    chain_id: u64,
    vault: Address,
) -> Result<bool, String> {
    let want = format!("{vault:#x}");
    update(owner, |c| {
        let Some(rec) = c.get_mut(&chain_id.to_string()) else {
            return false;
        };
        if rec.address == want && rec.deploy_tx.is_some() {
            rec.deploy_tx = None;
            return true;
        }
        false
    })
}

pub(super) fn remove_record(owner: &WalletOwner, chain_id: u64) -> Result<bool, String> {
    update(owner, |c| c.remove(&chain_id.to_string()).is_some())
}

#[cfg(test)]
pub(super) fn file_path() -> PathBuf {
    path().unwrap()
}
