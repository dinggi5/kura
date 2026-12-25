// 봉인 기준 직렬화와 계정 0 서명 검증. v1은 읽기 호환용, v2는 서명과 K_cp 커밋먼트를 묶는다.
use super::model::{json_hash, SealV1};
use crate::{policy::WalletOwner, wallet::protection::WALLET_VERSION_SEALED};
use alloy::primitives::{FixedBytes, Signature, B256};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use serde::{Deserialize, Serialize};

/// 이전 판이 남긴 서명 없는 기준. 읽기 호환용으로만 남긴다.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct AnchorV1 {
    pub(super) v: u8,
    pub(super) wallet_id: FixedBytes<16>,
    pub(super) seq: u64,
    pub(super) digest: B256,
    pub(super) min_wallet_version: u8,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct AnchorV2 {
    pub(super) v: u8,
    pub(super) owner: WalletOwner,
    #[serde(deserialize_with = "super::model::fixed")]
    pub(super) wallet_id: FixedBytes<16>,
    pub(super) seq: u64,
    #[serde(deserialize_with = "super::model::fixed")]
    pub(super) digest: B256,
    pub(super) min_wallet_version: u8,
    #[serde(deserialize_with = "super::model::fixed")]
    pub(super) checkpoint_key_commit: B256,
    #[serde(deserialize_with = "super::model::fixed")]
    pub(super) sig: FixedBytes<65>,
}

impl AnchorV2 {
    pub(super) fn message(&self) -> [u8; 130] {
        let mut m = [0; 130];
        m[..20].copy_from_slice(b"Kura/seal-anchor/v2\0");
        m[20] = self.v;
        m[21..41].copy_from_slice(&self.owner.as_bytes20());
        m[41..57].copy_from_slice(self.wallet_id.as_slice());
        m[57..65].copy_from_slice(&self.seq.to_be_bytes());
        m[65..97].copy_from_slice(self.digest.as_slice());
        m[97] = self.min_wallet_version;
        m[98..].copy_from_slice(self.checkpoint_key_commit.as_slice());
        m
    }

    pub(super) fn unsigned(record: &SealV1, commit: [u8; 32]) -> Self {
        Self {
            v: 2,
            owner: record.owner.clone(),
            wallet_id: record.wallet_id,
            seq: record.seq,
            digest: json_hash(record),
            min_wallet_version: WALLET_VERSION_SEALED,
            checkpoint_key_commit: commit.into(),
            sig: FixedBytes::ZERO,
        }
    }

    pub(super) fn sign(
        record: &SealV1,
        commit: [u8; 32],
        root: &PrivateKeySigner,
    ) -> Result<Self, String> {
        if root.address().as_slice() != record.owner.as_bytes20() {
            return Err(super::invalid());
        }
        let mut anchor = Self::unsigned(record, commit);
        anchor.sig = root
            .sign_message_sync(&anchor.message())
            .map_err(|_| super::invalid())?
            .as_bytes()
            .into();
        if !anchor.verify(&record.owner) {
            return Err(super::invalid());
        }
        Ok(anchor)
    }

    pub(super) fn verify(&self, owner: &WalletOwner) -> bool {
        if self.v != 2
            || self.owner != *owner
            || self.seq == 0
            || self.wallet_id.0 == [0; 16]
            || self.min_wallet_version < WALLET_VERSION_SEALED
            || self.checkpoint_key_commit == B256::ZERO
            || !matches!(self.sig[64], 27 | 28)
        {
            return false;
        }
        let Ok(sig) = Signature::from_raw(self.sig.as_slice()) else {
            return false;
        };
        sig.normalize_s().is_none()
            && sig
                .recover_address_from_msg(self.message())
                .is_ok_and(|a| a.into_array() == owner.as_bytes20())
    }
}
