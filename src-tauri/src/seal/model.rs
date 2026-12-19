use super::{invalid, CHAINS};
use crate::{
    chain::chain_by_id,
    limits::{parse_limit_eth, parse_limit_usdc, parse_usdc_nonneg},
    policy::{agents_hash_preimage, normalize_evm_address, WalletOwner},
    settings::{ChainLimits, Settings},
};
use alloy::primitives::{hex, keccak256, FixedBytes, B256};
use serde::{Deserialize, Deserializer, Serialize};

pub(super) const MAX_SEAL_BYTES: usize = 256 * 1024;

fn fixed<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<FixedBytes<N>, D::Error> {
    let raw = String::deserialize(d)?;
    let bytes = hex::decode_to_array::<_, N>(&raw).map_err(serde::de::Error::custom)?;
    if raw != hex::encode_prefixed(bytes) {
        return Err(serde::de::Error::custom("noncanonical hex"));
    }
    Ok(bytes.into())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct SealV1 {
    pub v: u8,
    pub owner: WalletOwner,
    #[serde(deserialize_with = "fixed")]
    pub wallet_id: FixedBytes<16>,
    pub seq: u64,
    #[serde(deserialize_with = "fixed")]
    pub settings_hash: B256,
    #[serde(deserialize_with = "fixed")]
    pub trusted_hash: B256,
    #[serde(deserialize_with = "fixed")]
    pub agents_hash: B256,
    pub snapshot: SealSnapshot,
    #[serde(deserialize_with = "fixed")]
    pub sig: FixedBytes<65>,
}

impl SealV1 {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_SEAL_BYTES {
            return Err(invalid());
        }
        let seal: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        // serde 구조체는 위치 기반 배열도 읽는다. 디스크 스키마는 이름이 있는 객체만 허용한다.
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let snapshot = &raw["snapshot"];
        let limits = &snapshot["settings"]["limits_by_chain"];
        if !snapshot["trusted"].is_object()
            || CHAINS.iter().any(|id| !limits[id.to_string()].is_object())
        {
            return Err(invalid());
        }
        Ok(seal)
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if bytes.len() > MAX_SEAL_BYTES {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

// 두 슬롯을 필수 필드로 선언해 중복·누락·비표준 체인 키를 모두 거부한다.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Chains<T> {
    #[serde(rename = "8453")]
    pub main: T,
    #[serde(rename = "84532")]
    pub test: T,
}

impl<T> Chains<T> {
    pub fn get(&self, id: u64) -> Result<&T, String> {
        match id {
            crate::policy::BASE_MAINNET_ID => Ok(&self.main),
            crate::policy::BASE_SEPOLIA_ID => Ok(&self.test),
            _ => Err(invalid()),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct SealSnapshot {
    pub settings: SealedSettings,
    pub trusted: Chains<Vec<String>>,
    /// `agents.json`이 없으면 None이라 기존 봉인의 직렬화와 해시가 그대로 유지된다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<super::registry::Registry>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct SealedSettings {
    pub wallet_owner: WalletOwner,
    pub chain_id: u64,
    #[serde(deserialize_with = "fixed")]
    pub rpc_hash: B256,
    pub auto_lock_mins: String,
    pub lock_on_blur: bool,
    pub auto_trusted_only: bool,
    pub agent_lookup: bool,
    pub notify_auto: bool,
    pub notify_hide_amount: bool,
    pub limits_by_chain: Chains<Units>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Units {
    pub single_usdc: String,
    pub daily_usdc: String,
    pub single_eth: String,
    pub daily_eth: String,
    pub auto_approve_usdc: String,
}

impl Units {
    fn parse(id: u64, l: &ChainLimits) -> Result<Self, String> {
        let c = chain_by_id(id).ok_or_else(invalid)?;
        let usdc = |s: &str| parse_limit_usdc(s, c.usdc_decimals, c.testnet);
        let eth = |s: &str| parse_limit_eth(s, c.testnet);
        Ok(Self {
            single_usdc: usdc(&l.single_usdc)?.to_string(),
            daily_usdc: usdc(&l.daily_usdc)?.to_string(),
            single_eth: eth(&l.single_eth)?.to_string(),
            daily_eth: eth(&l.daily_eth)?.to_string(),
            auto_approve_usdc: parse_usdc_nonneg(&l.auto_approve_usdc, c.usdc_decimals)?
                .to_string(),
        })
    }

    pub fn display(&self) -> Result<ChainLimits, String> {
        fn decimal(s: &str, places: usize) -> Result<String, String> {
            if s.is_empty() || s.len() > 77 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            let mut n = format!("{s:0>width$}", width = places + 1);
            n.insert(n.len() - places, '.');
            Ok(n.trim_end_matches('0').trim_end_matches('.').into())
        }
        Ok(ChainLimits {
            single_usdc: decimal(&self.single_usdc, 6)?,
            daily_usdc: decimal(&self.daily_usdc, 6)?,
            single_eth: decimal(&self.single_eth, 18)?,
            daily_eth: decimal(&self.daily_eth, 18)?,
            auto_approve_usdc: decimal(&self.auto_approve_usdc, 6)?,
        })
    }

    fn tuple(&self, id: u64) -> (u64, &str, &str, &str, &str, &str) {
        (
            id,
            &self.single_usdc,
            &self.daily_usdc,
            &self.single_eth,
            &self.daily_eth,
            &self.auto_approve_usdc,
        )
    }
}

impl SealedSettings {
    pub fn parse(s: &Settings, owner: &WalletOwner) -> Result<Self, String> {
        if s.wallet_owner
            .as_deref()
            .and_then(|x| WalletOwner::parse(x).ok())
            .as_ref()
            != Some(owner)
            || s.limits_by_chain.len() != CHAINS.len()
        {
            return Err(invalid());
        }
        let rpc = s.rpc_url.trim();
        if !rpc.is_empty() {
            let url = tauri::Url::parse(rpc).map_err(|_| invalid())?;
            if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
                return Err(invalid());
            }
        }
        let parse = |id: u64| {
            Units::parse(
                id,
                s.limits_by_chain.get(&id.to_string()).ok_or_else(invalid)?,
            )
        };
        let limits_by_chain = Chains {
            main: parse(CHAINS[0])?,
            test: parse(CHAINS[1])?,
        };
        if &Units::parse(s.chain_id, &s.top_limits())? != limits_by_chain.get(s.chain_id)? {
            return Err(invalid());
        }
        Ok(Self {
            wallet_owner: owner.clone(),
            chain_id: s.chain_id,
            rpc_hash: keccak256(rpc),
            auto_lock_mins: s
                .auto_lock_mins
                .trim()
                .parse::<u64>()
                .map_err(|_| invalid())?
                .to_string(),
            lock_on_blur: s.lock_on_blur,
            auto_trusted_only: s.auto_trusted_only,
            agent_lookup: s.agent_lookup,
            notify_auto: s.notify_auto,
            notify_hide_amount: s.notify_hide_amount,
            limits_by_chain,
        })
    }

    pub fn restore(&self, mut s: Settings) -> Result<Settings, String> {
        s.wallet_owner = Some(self.wallet_owner.to_string());
        s.chain_id = self.chain_id;
        if keccak256(s.rpc_url.trim()) != self.rpc_hash {
            s.rpc_url.clear();
        }
        s.auto_lock_mins.clone_from(&self.auto_lock_mins);
        s.lock_on_blur = self.lock_on_blur;
        s.auto_trusted_only = self.auto_trusted_only;
        s.agent_lookup = self.agent_lookup;
        s.notify_auto = self.notify_auto;
        s.notify_hide_amount = self.notify_hide_amount;
        s.limits_by_chain.clear();
        for id in CHAINS {
            s.limits_by_chain
                .insert(id.to_string(), self.limits_by_chain.get(id)?.display()?);
        }
        Ok(s.hydrated())
    }
}

pub(super) fn json_hash(value: impl Serialize) -> B256 {
    keccak256(serde_json::to_vec(&value).expect("serializable policy tuple"))
}

pub(super) fn addresses(input: &[String]) -> Result<Vec<String>, String> {
    let mut result = input
        .iter()
        .map(|s| normalize_evm_address(s).map_err(|_| invalid()))
        .collect::<Result<Vec<_>, _>>()?;
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

impl SealSnapshot {
    pub fn validate(&self) -> Result<(), String> {
        let s = &self.settings;
        let mut canonical =
            SealedSettings::parse(&s.restore(Settings::default())?, &s.wallet_owner)?;
        canonical.rpc_hash = s.rpc_hash;
        if canonical != *s {
            return Err(invalid());
        }
        for id in CHAINS {
            let list = self.trusted.get(id)?;
            if &addresses(list)? != list {
                return Err(invalid());
            }
        }
        if let Some(agents) = &self.agents {
            super::registry::validate(agents)?;
        }
        Ok(())
    }

    pub fn hashes(&self) -> (B256, B256, B256) {
        let s = &self.settings;
        let limits = &s.limits_by_chain;
        let settings_hash = json_hash((
            &s.wallet_owner,
            s.chain_id,
            s.rpc_hash,
            &s.auto_lock_mins,
            s.lock_on_blur,
            s.auto_trusted_only,
            s.agent_lookup,
            s.notify_auto,
            s.notify_hide_amount,
            [limits.main.tuple(CHAINS[0]), limits.test.tuple(CHAINS[1])],
        ));
        let trusted_hash = json_hash([
            (CHAINS[0], &self.trusted.main),
            (CHAINS[1], &self.trusted.test),
        ]);
        let agents_hash = keccak256(agents_hash_preimage(self.agents.as_ref()));
        (settings_hash, trusted_hash, agents_hash)
    }
}
