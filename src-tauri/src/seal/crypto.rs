use super::{
    invalid,
    model::{SealSnapshot, SealV1},
};
use crate::policy::WalletOwner;
use alloy::{
    primitives::{FixedBytes, Signature},
    signers::{local::PrivateKeySigner, SignerSync},
};

impl SealV1 {
    pub(super) fn message(&self) -> [u8; 163] {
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

    pub(super) fn sign(
        snapshot: SealSnapshot,
        id: [u8; 16],
        seq: u64,
        root: &PrivateKeySigner,
    ) -> Result<Self, String> {
        let (settings_hash, trusted_hash, agents_hash) = snapshot.hashes();
        let owner = snapshot.settings.wallet_owner.clone();
        let mut record = Self {
            v: 1,
            owner: owner.clone(),
            wallet_id: id.into(),
            seq,
            settings_hash,
            trusted_hash,
            agents_hash,
            snapshot,
            sig: FixedBytes::ZERO,
        };
        record.sig = root
            .sign_message_sync(&record.message())
            .map_err(|_| invalid())?
            .as_bytes()
            .into();
        record.verify(&owner, id)?;
        Ok(record)
    }

    pub(super) fn verify(&self, owner: &WalletOwner, id: [u8; 16]) -> Result<(), String> {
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
