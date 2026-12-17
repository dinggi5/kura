use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 계정을 전환해도 같은 시드에 속한 기록은 계정 0 주소로 구분한다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct WalletOwner(String);

impl WalletOwner {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let address = raw.trim();
        let hex = address
            .strip_prefix("0x")
            .or_else(|| address.strip_prefix("0X"))
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("Invalid wallet owner address")?;
        if hex.bytes().all(|b| b == b'0') {
            return Err("Wallet owner cannot be the zero address".into());
        }
        Ok(Self(address.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_bytes20(&self) -> [u8; 20] {
        let hex = &self.0[2..];
        std::array::from_fn(|i| {
            u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("validated wallet address")
        })
    }
}

/// 보조 계정 목록 인증용 결정적 서명 메시지 바이트를 구성한다.
/// 라벨·활성 인덱스는 제외하고 `(wallet_id, owner, [(index, addr20)...])`만 고정 길이로 결합한다.
pub fn wallet_accounts_sign_message(
    owner: &WalletOwner,
    wallet_id: &[u8; 16],
    accounts: &[(u32, [u8; 20])],
) -> Vec<u8> {
    let mut sorted = accounts.to_vec();
    sorted.sort_by_key(|(idx, _)| *idx);
    let mut out = Vec::with_capacity(24 + 20 + 16 + 4 + sorted.len() * 24);
    out.extend_from_slice(b"Kura/wallet-accounts/v1\0");
    out.extend_from_slice(&owner.as_bytes20());
    out.extend_from_slice(wallet_id);
    out.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
    for (idx, addr) in sorted {
        out.extend_from_slice(&idx.to_be_bytes());
        out.extend_from_slice(&addr);
    }
    out
}

impl fmt::Display for WalletOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WalletOwner {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// 같은 소유자의 기록이 중복 키로 덮어써지기 전에 거부한다.
pub fn deserialize_by_owner<'de, D, T>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    use serde::de::{Error, MapAccess, Visitor};
    use std::collections::BTreeMap;
    use std::marker::PhantomData;

    struct Owners<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Owners<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object keyed by wallet owner")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut owners = BTreeMap::new();
            while let Some((owner, entry)) = map.next_entry::<WalletOwner, T>()? {
                if owners.insert(owner.0, entry).is_some() {
                    return Err(A::Error::custom("duplicate wallet owner"));
                }
            }
            Ok(owners)
        }
    }

    deserializer.deserialize_map(Owners(PhantomData))
}
