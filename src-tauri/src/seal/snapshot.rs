// 화면용 설정 복구·기본값 보충을 거치지 않고 같은 바이트에서 정책과 RPC를 읽는다.
use super::{
    invalid,
    model::{
        addresses, seller_chains, sellers, Chains, SealSnapshot, SealedSettings, Units,
        MAX_SEAL_BYTES,
    },
    storage::{read, write, FileData},
    CHAINS, STALE,
};
use crate::{
    policy::{chain_file_name, TrustedSeller, WalletOwner},
    settings::Settings,
    store::{create_durable, data_dir},
    trusted::store::TrustedFileV2,
};
use serde::Deserialize;
use std::path::PathBuf;

const MAX_POLICY: usize = 4 * 1024 * 1024;

pub(super) struct Disk {
    pub seal: FileData,
    pub settings: FileData,
    pub trusted: [FileData; 2],
    pub agents: FileData,
}

pub(super) struct Current {
    pub snapshot: SealSnapshot,
    pub settings: Settings,
}

fn trusted_path(id: u64) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(chain_file_name(id, "trusted")))
}

impl Disk {
    pub fn read() -> Result<Self, String> {
        let dir = data_dir()?;
        Ok(Self {
            seal: read(&dir.join("seal.json"), MAX_SEAL_BYTES),
            settings: read(&dir.join("settings.json"), MAX_POLICY),
            trusted: [
                read(&trusted_path(CHAINS[0])?, MAX_POLICY),
                read(&trusted_path(CHAINS[1])?, MAX_POLICY),
            ],
            agents: super::registry::read_file()?,
        })
    }

    pub fn files(&self) -> [&FileData; 4] {
        [
            &self.seal,
            &self.settings,
            &self.trusted[0],
            &self.trusted[1],
        ]
    }

    pub fn current(&self, owner: &WalletOwner, legacy: bool) -> Result<Current, String> {
        let settings = if legacy && matches!(self.settings, FileData::Missing) {
            let mut settings = crate::settings::Settings::conservative().hydrated();
            settings.wallet_owner = Some(owner.to_string());
            settings
        } else {
            parse_settings(self.settings.bytes()?, owner, legacy)?
        };
        let list = |file: &FileData| {
            let trusted = parse_trusted(file, legacy)?;
            let addrs = addresses(
                trusted
                    .by_owner
                    .get(owner.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            )?;
            let sellers = sellers(&crate::trusted::store::sellers_for(&trusted, owner))?;
            Ok::<_, String>((addrs, sellers))
        };
        let (main, main_sellers) = list(&self.trusted[0])?;
        let (test, test_sellers) = list(&self.trusted[1])?;
        let snapshot = SealSnapshot {
            settings: SealedSettings::parse(&settings, owner)?,
            trusted: Chains { main, test },
            agents: super::registry::parse(&self.agents)?,
            trusted_sellers: seller_chains(main_sellers, test_sellers),
        };
        Ok(Current { snapshot, settings })
    }

    pub fn reset_trusted(&self, owner: &WalletOwner) -> Result<(), String> {
        self.save_trusted(owner, &Chains::default(), None, true)
    }

    // 다른 지갑 버킷은 정규화하거나 삭제하지 않는다.
    pub fn write_trusted(
        &self,
        owner: &WalletOwner,
        lists: &Chains<Vec<String>>,
        sellers: Option<&Chains<Vec<TrustedSeller>>>,
    ) -> Result<(), String> {
        self.save_trusted(owner, lists, sellers, false)
    }

    fn save_trusted(
        &self,
        owner: &WalletOwner,
        lists: &Chains<Vec<String>>,
        sellers: Option<&Chains<Vec<TrustedSeller>>>,
        reset: bool,
    ) -> Result<(), String> {
        for (id, raw) in CHAINS.into_iter().zip(&self.trusted) {
            let path = trusted_path(id)?;
            let mut file = match parse_trusted(raw, true) {
                Ok(file) => file,
                Err(_) if reset => {
                    let backup =
                        path.with_extension(format!("json.broken.{}", crate::store::now_secs()));
                    if matches!(raw, FileData::Oversize(_)) {
                        // 크기 제한을 넘은 원본은 메모리에 올리지 않고 교체 전에 보존한다.
                        if read(&path, MAX_POLICY).evidence() != raw.evidence() {
                            return Err(STALE.into());
                        }
                        std::fs::hard_link(&path, &backup).map_err(|_| invalid())?;
                        std::fs::File::open(data_dir()?)
                            .and_then(|f| f.sync_all())
                            .map_err(|_| invalid())?;
                        TrustedFileV2::default()
                    } else {
                        let bytes = raw.bytes()?;
                        super::durable(create_durable(&backup, bytes))?;
                        salvage_buckets(bytes)
                    }
                }
                Err(e) => return Err(e),
            };
            if let FileData::Bytes(bytes) = raw {
                if is_array(bytes) && parse_trusted(raw, true).is_ok() {
                    let backup = path.with_extension("legacy.json");
                    if !backup.try_exists().map_err(|_| invalid())? {
                        create_durable(&backup, bytes).map_err(|_| invalid())?;
                        let mut perms = backup.metadata().map_err(|_| invalid())?.permissions();
                        perms.set_readonly(true);
                        std::fs::set_permissions(&backup, perms).map_err(|_| invalid())?;
                    }
                }
            }
            file.by_owner
                .insert(owner.to_string(), lists.get(id)?.clone());
            match sellers.map(|s| s.get(id)).transpose()? {
                Some(list) if !list.is_empty() => {
                    file.sellers_by_owner.insert(owner.to_string(), list.clone());
                }
                _ => {
                    file.sellers_by_owner.remove(owner.as_str());
                }
            }
            if read(&path, MAX_POLICY).evidence() != raw.evidence() {
                return Err(STALE.into());
            }
            write(&path, &file)?;
        }
        Ok(())
    }

    pub fn has_unassigned_trust(&self) -> bool {
        self.trusted.iter().any(|raw| {
            raw.bytes().is_ok_and(|bytes| {
                is_array(bytes)
                    && serde_json::from_slice::<Vec<serde::de::IgnoredAny>>(bytes)
                        .is_ok_and(|addresses| !addresses.is_empty())
            })
        })
    }

    pub fn can_write_trusted(&self) -> bool {
        self.trusted.iter().all(|f| parse_trusted(f, true).is_ok())
    }
}

fn salvage_buckets(bytes: &[u8]) -> TrustedFileV2 {
    type Raw = std::collections::BTreeMap<String, serde_json::Value>;
    #[derive(Deserialize)]
    struct Buckets {
        v: u8,
        #[serde(deserialize_with = "crate::policy::owner::deserialize_by_owner")]
        by_owner: Raw,
        #[serde(
            default,
            deserialize_with = "crate::policy::owner::deserialize_by_owner"
        )]
        sellers_by_owner: Raw,
    }
    let mut file = TrustedFileV2::default();
    if let Ok(Buckets {
        v: 2,
        by_owner,
        sellers_by_owner,
    }) = serde_json::from_slice(bytes)
    {
        for (owner, raw) in by_owner {
            if let Ok(list) = serde_json::from_value(raw) {
                file.by_owner.insert(owner, list);
            }
        }
        for (owner, raw) in sellers_by_owner {
            let list = serde_json::from_value::<Vec<TrustedSeller>>(raw)
                .ok()
                .and_then(|l| crate::trusted::store::normalize_sellers(&l).ok());
            if let Some(list) = list.filter(|l| !l.is_empty()) {
                file.sellers_by_owner.insert(owner, list);
            }
        }
    }
    file
}

fn is_array(bytes: &[u8]) -> bool {
    bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[')
}

fn parse_trusted(raw: &FileData, legacy: bool) -> Result<TrustedFileV2, String> {
    if legacy && matches!(raw, FileData::Missing) {
        return Ok(TrustedFileV2::default());
    }
    let bytes = raw.bytes()?;
    if is_array(bytes) {
        if !legacy {
            return Err(invalid());
        }
        serde_json::from_slice::<Vec<serde::de::IgnoredAny>>(bytes).map_err(|_| invalid())?;
        return Ok(TrustedFileV2::default());
    }
    let file: TrustedFileV2 = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if file.v != 2 {
        return Err(invalid());
    }
    Ok(file)
}

// Settings의 호환 기본값이 필드 삭제를 숨기지 않게 하고, 맵 수집 전 중복 키를 잡는다.
#[derive(Deserialize)]
struct StrictChains {
    #[serde(rename = "limits_by_chain")]
    _limits: Chains<Units>,
}

fn parse_settings(bytes: &[u8], owner: &WalletOwner, legacy: bool) -> Result<Settings, String> {
    let mut s: Settings = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if !raw.is_object() {
        return Err(invalid());
    }
    if legacy {
        if s.wallet_owner.is_none() {
            if raw.get("wallet_owner").is_some() {
                return Err(invalid());
            }
            s.wallet_owner = Some(owner.to_string());
        }
        if s.limits_by_chain.is_empty() {
            return Ok(s.hydrated());
        }
    }
    serde_json::from_slice::<StrictChains>(bytes).map_err(|_| invalid())?;
    let required = [
        "chain_id",
        "rpc_url",
        "auto_lock_mins",
        "auto_approve_usdc",
        "auto_trusted_only",
        "lock_on_blur",
        "agent_lookup",
        "notify_auto",
        "notify_hide_amount",
    ];
    if required.iter().any(|k| raw.get(k).is_none())
        || CHAINS
            .iter()
            .any(|id| !raw["limits_by_chain"][id.to_string()].is_object())
    {
        return Err(invalid());
    }
    Ok(s)
}

pub(super) fn write_settings(s: &Settings) -> Result<(), String> {
    let _guard = crate::settings::settings_guard();
    let path = data_dir()?.join("settings.json");
    if !s
        .wallet_owner
        .as_deref()
        .and_then(|o| WalletOwner::parse(o).ok())
        .is_some_and(|o| s.wallet_owner_matches(&o))
    {
        // 이전 초기화 쓰기 실패로 남은 플래그는 기존 저장 경로에서만 해제할 수 있다.
        if !s.auto_trusted_only
            || s.limits_by_chain
                .values()
                .any(|l| l.auto_approve_usdc != "0" || l.auto_daily_usdc != "0")
        {
            return Err(invalid());
        }
        crate::settings::save_settings(s)?;
    }
    write(&path, s)
}

pub(super) fn initial_settings(
    data: &FileData,
    owner: &WalletOwner,
) -> Result<SealedSettings, String> {
    let mut s = if matches!(data, FileData::Missing) {
        crate::settings::read_settings_for_update()
            .ok_or_else(invalid)?
            .hydrated()
    } else {
        parse_settings(data.bytes()?, owner, true)?
    };
    s.wallet_owner = Some(owner.to_string());
    let mut expected = SealedSettings::parse(&s, owner)?;
    expected.auto_trusted_only = true;
    for units in [
        &mut expected.limits_by_chain.main,
        &mut expected.limits_by_chain.test,
    ] {
        units.auto_approve_usdc = "0".into();
        units.auto_daily_usdc = None;
    }
    Ok(expected)
}
