// 암호문 인증이 끝난 뒤에만 지갑 인스턴스와 서명자를 함께 전달한다.
use super::{crypto, identity, EncryptedWallet};
use crate::{i18n::ts, policy::WalletOwner};
use alloy::primitives::{hex, keccak256, Signature};
use alloy::signers::local::PrivateKeySigner;
use alloy::signers::SignerSync;
use zeroize::Zeroizing;

pub(crate) const WALLET_VERSION_SEALED: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalletProtection {
    Legacy,
    Sealed { wallet_id: [u8; 16] },
}

pub(crate) struct DecryptedWallet {
    pub(crate) phrase: Zeroizing<String>,
    pub(crate) protection: WalletProtection,
}

pub(crate) struct VerifiedSigners {
    pub(crate) owner: WalletOwner,
    pub(crate) payment: PrivateKeySigner,
    pub(crate) seal: PrivateKeySigner,
    pub(crate) protection: WalletProtection,
    pub(crate) account: u32,
    pub(crate) fingerprint: [u8; 32],
}

pub(crate) fn damaged() -> String {
    ts!(
        "지갑 보호 정보를 확인할 수 없습니다.",
        "Couldn't verify the wallet protection data."
    )
    .into()
}

// 명시적인 null은 필드 생략과 구분한다.
pub(super) fn present_id<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    use serde::Deserialize;
    String::deserialize(d).map(Some)
}

impl WalletProtection {
    pub(crate) fn id(self) -> Result<[u8; 16], String> {
        match self {
            Self::Sealed { wallet_id } => Ok(wallet_id),
            Self::Legacy => Err(damaged()),
        }
    }

    pub(super) fn aad(self, address: &str) -> Result<Vec<u8>, String> {
        let Self::Sealed { wallet_id } = self else {
            return Ok(Vec::new());
        };
        let owner = WalletOwner::parse(address).map_err(|_| damaged())?;
        let mut aad = Vec::with_capacity(65);
        aad.extend_from_slice(b"Kura/wallet/v4/seal-required\0");
        aad.extend_from_slice(&owner.as_bytes20());
        aad.extend_from_slice(&wallet_id);
        Ok(aad)
    }
}

impl EncryptedWallet {
    pub(crate) fn protection(&self) -> Result<WalletProtection, String> {
        match (self.version, self.wallet_id.as_deref()) {
            (2 | 3, None) => Ok(WalletProtection::Legacy),
            (WALLET_VERSION_SEALED, Some(raw)) => {
                let wallet_id = hex::decode_to_array::<_, 16>(raw).map_err(|_| damaged())?;
                if raw != hex::encode_prefixed(wallet_id) || wallet_id == [0; 16] {
                    return Err(damaged());
                }
                Ok(WalletProtection::Sealed { wallet_id })
            }
            _ => Err(damaged()),
        }
    }

    // 바뀔 수 있는 계정 메타데이터는 제외한다. 비밀번호나 암호문 교체는 감지한다.
    pub(crate) fn fingerprint(&self) -> [u8; 32] {
        keccak256(
            serde_json::to_vec(&(
                self.version,
                self.address.trim().to_ascii_lowercase(),
                &self.wallet_id,
                &self.salt,
                &self.nonce,
                &self.ciphertext,
                self.kdf_m,
                self.kdf_t,
                self.kdf_p,
            ))
            .expect("wallet header"),
        )
        .0
    }

    // 정규화 과정에서 가려질 수 있는 중복 인덱스도 결제 직전까지 모두 대조한다.
    pub(crate) fn matches_accounts(
        &self,
        owner: &WalletOwner,
        account: u32,
        payment: [u8; 20],
    ) -> bool {
        let mut found = account == 0 && payment == owner.as_bytes20();
        for a in &self.accounts {
            let expected = if a.index == 0 {
                owner.as_bytes20()
            } else if a.index == account {
                found = true;
                payment
            } else {
                continue;
            };
            if WalletOwner::parse(&a.address).map(|o| o.as_bytes20()) != Ok(expected) {
                return false;
            }
        }
        found
    }

    fn accounts_message(&self, owner: &WalletOwner) -> Result<Vec<u8>, String> {
        let entries = self
            .accounts()
            .into_iter()
            .map(|a| Ok((a.index, WalletOwner::parse(&a.address)?.as_bytes20())))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(kura_shared::wallet_accounts_sign_message(
            owner,
            &self.protection()?.id()?,
            &entries,
        ))
    }

    pub(crate) fn accounts_verified(&self) -> bool {
        let Ok(owner) = identity::root_owner_from_encrypted(self) else {
            return false;
        };
        if self.active != 0 && !self.accounts().iter().any(|a| a.index == self.active) {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        for account in &self.accounts {
            if !seen.insert(account.index) {
                return false;
            }
            if account.index == 0
                && WalletOwner::parse(&account.address).ok().as_ref() != Some(&owner)
            {
                return false;
            }
        }
        if self.accounts.iter().all(|a| a.index == 0) {
            return true;
        }
        let verify = || -> Option<bool> {
            let raw = self.accounts_sig.as_ref()?;
            let bytes = hex::decode_to_array::<_, 65>(raw).ok()?;
            if !matches!(bytes[64], 27 | 28) || *raw != hex::encode_prefixed(bytes) {
                return None;
            }
            let sig = Signature::from_raw(&bytes).ok()?;
            let message = self.accounts_message(&owner).ok()?;
            Some(
                sig.normalize_s().is_none()
                    && sig.recover_address_from_msg(message).ok()?.into_array()
                        == owner.as_bytes20(),
            )
        };
        verify() == Some(true)
    }

    // 디스크의 주소를 그대로 재서명하면 기존 변조까지 인증하게 된다.
    pub(super) fn derive_and_sign_accounts(&mut self, phrase: &str) -> Result<(), String> {
        let root = crypto::signer_from_phrase(phrase)?;
        let owner = identity::root_owner_from_encrypted(self)?;
        if root.address().into_array() != owner.as_bytes20() {
            return Err(damaged());
        }
        self.accounts.sort_by_key(|a| a.index);
        self.accounts.dedup_by_key(|a| a.index);
        for account in &mut self.accounts {
            account.address = match account.index {
                0 => root.address(),
                1..=0x7fff_ffff => crypto::signer_for_account(phrase, account.index)?.address(),
                _ => return Err(damaged()),
            }
            .to_string();
        }
        if self.active != 0 && !self.accounts.iter().any(|a| a.index == self.active) {
            self.active = 0;
        }
        let sig = root
            .sign_message_sync(&self.accounts_message(&owner)?)
            .map_err(|_| damaged())?;
        self.accounts_sig = Some(hex::encode_prefixed(sig.as_bytes()));
        Ok(())
    }

    pub(crate) fn signers(&self, phrase: &str, account: u32) -> Result<VerifiedSigners, String> {
        let (owner, seal) = identity::verify_encrypted_and_derive(phrase, self, 0)?;
        let payment = if account == 0 {
            seal.clone()
        } else {
            if !self.accounts.iter().any(|a| a.index == account) {
                return Err(damaged());
            }
            identity::verify_encrypted_and_derive(phrase, self, account)?.1
        };
        Ok(VerifiedSigners {
            owner,
            payment,
            seal,
            protection: self.protection()?,
            account,
            fingerprint: self.fingerprint(),
        })
    }

    pub(crate) fn prepare_v4(
        &self,
        password: &str,
        decrypted: &DecryptedWallet,
    ) -> Result<Self, String> {
        if decrypted.protection != self.protection()? {
            return Err(damaged());
        }
        identity::verify_encrypted_and_derive(&decrypted.phrase, self, 0)?;
        crypto::encrypt_wallet(&decrypted.phrase, &self.address, password)
    }
}
