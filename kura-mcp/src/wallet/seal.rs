// ~/.kura/seal.json 읽기 전용 교차 검증.
// 지갑 파일의 루트 주소·지갑 식별자가 서명된 봉인과 일치할 때만 입금 주소 노출을 허용한다.

use crate::ts;
use alloy::primitives::{hex, keccak256, FixedBytes, Signature, B256};
use kura_shared::{
    agent_id_ok, agents_hash_preimage, normalize_evm_address, RegisteredAgent, TrustedSeller,
    WalletOwner, BASE_MAINNET_ID, BASE_SEPOLIA_ID, MAX_REGISTERED_AGENTS, MAX_TRUSTED_SELLERS,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

const MAX_SEAL_BYTES: usize = 256 * 1024;
const CHAINS: [u64; 2] = [BASE_MAINNET_ID, BASE_SEPOLIA_ID];

fn invalid() -> String {
    ts!(
        "지갑 보호 기록을 확인할 수 없어 입금 주소를 표시하지 않습니다. 지갑 앱에서 설정 보호 상태를 확인하십시오.",
        "Couldn't verify the wallet seal. Deposit addresses are hidden until you check settings protection in the wallet app."
    )
    .into()
}

fn fixed<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<FixedBytes<N>, D::Error> {
    let raw = String::deserialize(d)?;
    let bytes = hex::decode_to_array::<_, N>(&raw).map_err(serde::de::Error::custom)?;
    if raw != hex::encode_prefixed(bytes) {
        return Err(serde::de::Error::custom("noncanonical hex"));
    }
    Ok(bytes.into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealV1 {
    v: u8,
    owner: WalletOwner,
    #[serde(deserialize_with = "fixed")]
    wallet_id: FixedBytes<16>,
    seq: u64,
    #[serde(deserialize_with = "fixed")]
    settings_hash: B256,
    #[serde(deserialize_with = "fixed")]
    trusted_hash: B256,
    #[serde(deserialize_with = "fixed")]
    agents_hash: B256,
    snapshot: SealSnapshot,
    #[serde(deserialize_with = "fixed")]
    sig: FixedBytes<65>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chains<T> {
    #[serde(rename = "8453")]
    main: T,
    #[serde(rename = "84532")]
    test: T,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealSnapshot {
    settings: SealedSettings,
    trusted: Chains<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agents: Option<BTreeMap<String, RegisteredAgent>>,
    /// 앱 봉인과 같은 규칙: 두 체인 모두 비어 있으면 필드 자체가 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trusted_sellers: Option<Chains<Vec<TrustedSeller>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedSettings {
    wallet_owner: WalletOwner,
    chain_id: u64,
    #[serde(deserialize_with = "fixed")]
    rpc_hash: B256,
    auto_lock_mins: String,
    lock_on_blur: bool,
    auto_trusted_only: bool,
    agent_lookup: bool,
    notify_auto: bool,
    notify_hide_amount: bool,
    limits_by_chain: Chains<Units>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Units {
    single_usdc: String,
    daily_usdc: String,
    single_eth: String,
    daily_eth: String,
    auto_approve_usdc: String,
    /// 자율 하루 한도. "0"은 필드 없음으로만 적는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto_daily_usdc: Option<String>,
}

fn units_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 77
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
}

impl Units {
    fn valid(&self) -> bool {
        [
            &self.single_usdc,
            &self.daily_usdc,
            &self.single_eth,
            &self.daily_eth,
            &self.auto_approve_usdc,
        ]
        .into_iter()
        .all(|s| units_ok(s))
            && self
                .auto_daily_usdc
                .as_deref()
                .is_none_or(|s| units_ok(s) && s != "0")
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

fn json_hash(value: impl Serialize) -> B256 {
    keccak256(serde_json::to_vec(&value).expect("serializable seal tuple"))
}

fn head_ok(head: &str) -> bool {
    head.len() == 64
        && head
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl SealSnapshot {
    fn validate(&self) -> Result<(), String> {
        let s = &self.settings;
        if !matches!(s.chain_id, BASE_MAINNET_ID | BASE_SEPOLIA_ID)
            || s.auto_lock_mins
                .parse::<u64>()
                .ok()
                .is_none_or(|n| n.to_string() != s.auto_lock_mins)
            || !s.limits_by_chain.main.valid()
            || !s.limits_by_chain.test.valid()
        {
            return Err(invalid());
        }
        for list in [&self.trusted.main, &self.trusted.test] {
            if !list
                .iter()
                .all(|addr| normalize_evm_address(addr).as_deref() == Ok(addr.as_str()))
                || !list.windows(2).all(|w| w[0] < w[1])
            {
                return Err(invalid());
            }
        }
        if let Some(sellers) = &self.trusted_sellers {
            let canonical = |list: &[TrustedSeller]| {
                list.len() <= MAX_TRUSTED_SELLERS
                    && list.windows(2).all(|w| w[0] < w[1])
                    && list.iter().all(|s| {
                        TrustedSeller::normalize(&s.origin, &s.pay_to).as_ref() == Ok(s)
                    })
            };
            if (sellers.main.is_empty() && sellers.test.is_empty())
                || !canonical(&sellers.main)
                || !canonical(&sellers.test)
            {
                return Err(invalid());
            }
        }
        if let Some(agents) = &self.agents {
            if agents.len() > MAX_REGISTERED_AGENTS {
                return Err(invalid());
            }
            for (id, agent) in agents {
                if !agent_id_ok(id)
                    || normalize_evm_address(&agent.address).as_deref()
                        != Ok(agent.address.as_str())
                    || agent
                        .mandate_heads
                        .iter()
                        .any(|(chain, head)| !CHAINS.contains(chain) || !head_ok(head))
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    /// 앱 봉인(`src-tauri/src/seal/model.rs`)과 같은 원상. 새 필드가 없으면 기존 판 그대로 해시한다.
    fn hashes(&self) -> (B256, B256, B256) {
        let s = &self.settings;
        let limits = &s.limits_by_chain;
        let base = (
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
        );
        let settings_hash =
            if limits.main.auto_daily_usdc.is_none() && limits.test.auto_daily_usdc.is_none() {
                json_hash(base)
            } else {
                json_hash((
                    "settings-v2",
                    base,
                    [&limits.main.auto_daily_usdc, &limits.test.auto_daily_usdc],
                ))
            };
        let trusted = [
            (CHAINS[0], &self.trusted.main),
            (CHAINS[1], &self.trusted.test),
        ];
        let trusted_hash = match &self.trusted_sellers {
            None => json_hash(trusted),
            Some(list) => json_hash((
                "trusted-v2",
                trusted,
                [(CHAINS[0], &list.main), (CHAINS[1], &list.test)],
            )),
        };
        let agents_hash = keccak256(agents_hash_preimage(self.agents.as_ref()));
        (settings_hash, trusted_hash, agents_hash)
    }
}

impl SealV1 {
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_SEAL_BYTES {
            return Err(invalid());
        }
        let seal: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        // serde 구조체는 위치 기반 배열도 읽는다. 디스크 스키마는 이름이 있는 객체만 허용한다.
        let raw: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let snapshot = &raw["snapshot"];
        let settings = &snapshot["settings"];
        let limits = &settings["limits_by_chain"];
        let agents_ok = snapshot.get("agents").is_none_or(|a| {
            a.as_object().is_some_and(|map| {
                map.values().all(|v| {
                    v.is_object() && v.get("mandate_heads").is_none_or(|mh| mh.is_object())
                })
            })
        });
        let sellers_ok = snapshot.get("trusted_sellers").is_none_or(|t| {
            t.is_object()
                && CHAINS.iter().all(|id| {
                    t[id.to_string()]
                        .as_array()
                        .is_some_and(|list| list.iter().all(Value::is_object))
                })
        });
        if !raw.is_object()
            || !snapshot.is_object()
            || !settings.is_object()
            || !snapshot["trusted"].is_object()
            || !limits.is_object()
            || !agents_ok
            || !sellers_ok
            || CHAINS.iter().any(|id| !limits[id.to_string()].is_object())
        {
            return Err(invalid());
        }
        Ok(seal)
    }

    fn message(&self) -> [u8; 163] {
        let mut m = [0; 163];
        m[..22].copy_from_slice(b"Kura/settings-seal/v1\0");
        m[22] = self.v;
        m[23..43].copy_from_slice(&self.owner.as_bytes20());
        m[43..59].copy_from_slice(self.wallet_id.as_slice());
        m[59..67].copy_from_slice(&self.seq.to_be_bytes());
        m[67..99].copy_from_slice(self.settings_hash.as_slice());
        m[99..131].copy_from_slice(self.trusted_hash.as_slice());
        m[131..].copy_from_slice(self.agents_hash.as_slice());
        m
    }

    fn verify(&self, owner: &WalletOwner, id: [u8; 16]) -> Result<(), String> {
        if self.v != 1
            || self.seq == 0
            || id == [0; 16]
            || self.wallet_id.0 != id
            || self.owner != *owner
            || self.snapshot.settings.wallet_owner != *owner
            || !matches!(self.sig[64], 27 | 28)
        {
            return Err(invalid());
        }
        self.snapshot.validate()?;
        if self.snapshot.hashes() != (self.settings_hash, self.trusted_hash, self.agents_hash) {
            return Err(invalid());
        }
        let sig = Signature::from_raw(self.sig.as_slice()).map_err(|_| invalid())?;
        if sig.normalize_s().is_some()
            || sig
                .recover_address_from_msg(self.message())
                .map_err(|_| invalid())?
                .into_array()
                != owner.as_bytes20()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn read_seal_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(invalid()),
    };
    if meta.len() > MAX_SEAL_BYTES as u64 {
        return Err(invalid());
    }
    let mut buf = Vec::new();
    match fs::File::open(path).and_then(|f| f.take(MAX_SEAL_BYTES as u64 + 1).read_to_end(&mut buf))
    {
        Ok(n) if n <= MAX_SEAL_BYTES => Ok(Some(buf)),
        _ => Err(invalid()),
    }
}

/// 봉인이 존재할 때 평문 지갑으로의 다운그레이드를 차단한다.
pub(super) fn ensure_absent(dir: &Path) -> Result<(), String> {
    match read_seal_bytes(&dir.join("seal.json"))? {
        None => Ok(()),
        Some(_) => Err(invalid()),
    }
}

/// 데이터 디렉터리의 `seal.json`과 `wallet.enc` 메타데이터를 교차 검증한다.
/// 봉인이 존재하거나 v4 지갑(`version >= 4` 또는 `wallet_id` 보유)이면 서명된 봉인 일치를 요구한다.
pub(super) fn verify_for_wallet(
    dir: &Path,
    address: &str,
    wallet_id: Option<&str>,
    version: u8,
) -> Result<(), String> {
    let requires_seal = version >= 4 || wallet_id.is_some();
    let Some(bytes) = read_seal_bytes(&dir.join("seal.json"))? else {
        return if requires_seal { Err(invalid()) } else { Ok(()) };
    };
    let owner = WalletOwner::parse(address).map_err(|_| invalid())?;
    let id = super::accounts::decode::<16>(wallet_id).map_err(|_| invalid())?;
    let seal = SealV1::decode(&bytes)?;
    seal.verify(&owner, id)
}
