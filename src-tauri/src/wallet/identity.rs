use super::{crypto, storage, EncryptedWallet};
use crate::i18n::ts;
use crate::policy::WalletOwner;
use alloy::signers::local::PrivateKeySigner;

fn root_mismatch() -> String {
    ts!(
        "지갑의 0번 계정 주소가 복구 문구와 일치하지 않아요. 지갑 파일을 확인해 주세요.",
        "The wallet's account 0 address doesn't match the recovery phrase. Check the wallet file."
    )
    .into()
}

pub(crate) fn root_owner_from_encrypted(w: &EncryptedWallet) -> Result<WalletOwner, String> {
    WalletOwner::parse(&w.address).map_err(|_| {
        ts!(
            "지갑 파일의 0번 계정 주소가 올바르지 않아요.",
            "The wallet file contains an invalid account 0 address."
        )
        .into()
    })
}

pub(crate) fn current_root_owner() -> Result<WalletOwner, String> {
    root_owner_from_encrypted(&storage::read_encrypted()?)
}

pub(crate) fn verify_mnemonic_root(mnemonic: &str, expected: &WalletOwner) -> Result<(), String> {
    if WalletOwner::parse(&crypto::derive_address(mnemonic)?)? != *expected {
        return Err(root_mismatch());
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn verify_encrypted_and_derive(
    mnemonic: &str,
    w: &EncryptedWallet,
    index: u32,
) -> Result<(WalletOwner, PrivateKeySigner), String> {
    let owner = root_owner_from_encrypted(w)?;
    if index != 0 {
        verify_mnemonic_root(mnemonic, &owner)?;
    }
    let signer = crypto::signer_for_account(mnemonic, index)?;
    let address = WalletOwner::parse(&signer.address().to_string())?;
    if index == 0 && address != owner {
        return Err(root_mismatch());
    }

    // 정규화한 목록에서는 중복 인덱스와 변조된 0번 주소가 가려진다.
    for account in w.accounts.iter().filter(|a| a.index == index) {
        if WalletOwner::parse(&account.address).as_ref() != Ok(&address) {
            return Err(ts!(
                "저장된 계정 주소가 복구 문구에서 파생한 주소와 일치하지 않아요.",
                "The saved account address doesn't match the address derived from the recovery phrase."
            )
            .into());
        }
    }
    Ok((owner, signer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_dir;
    use std::fs;

    const PHRASE: &str = "test test test test test test test test test test test junk";
    const ROOT: &str = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266";
    const SECOND: &str = "0x70997970c51812dc3a010c7d01b50e0d17dc79c8";

    fn wallet() -> EncryptedWallet {
        serde_json::from_value(serde_json::json!({
            "version": 3, "address": ROOT, "active": 1,
            "salt": "", "nonce": "", "ciphertext": "",
            "accounts": [{"index": 1, "address": SECOND}]
        }))
        .unwrap()
    }

    #[test]
    fn active_account_does_not_change_owner() {
        let _dir = test_dir::use_temp("root-owner");
        let w = wallet();
        storage::write_encrypted(&w).unwrap();
        let (owner, signer) = verify_encrypted_and_derive(PHRASE, &w, w.active).unwrap();
        assert_eq!(owner, WalletOwner::parse(ROOT).unwrap());
        assert_eq!(current_root_owner().unwrap(), owner);
        assert!(signer.address().to_string().eq_ignore_ascii_case(SECOND));
        assert_eq!(verify_encrypted_and_derive(PHRASE, &w, 0).unwrap().0, owner);
    }

    #[test]
    fn mismatched_root_blocks_all_accounts() {
        let mut w = wallet();
        w.address = SECOND.into();
        let expected = root_owner_from_encrypted(&w).unwrap();
        assert!(verify_mnemonic_root(PHRASE, &expected).is_err());
        for index in [0, 1] {
            assert!(verify_encrypted_and_derive(PHRASE, &w, index).is_err());
        }
    }

    #[test]
    fn checks_every_stored_address_for_requested_index() {
        let mut w = wallet();
        let mut bad = w.accounts[0].clone();
        bad.address = ROOT.into();
        w.accounts.push(bad);
        assert!(verify_encrypted_and_derive(PHRASE, &w, 1).is_err());
        w.accounts[0].index = 0;
        assert!(verify_encrypted_and_derive(PHRASE, &w, 0).is_err());
        w.accounts.clear();
        assert!(verify_encrypted_and_derive(PHRASE, &w, 1).is_ok());
    }

    #[test]
    fn missing_corrupt_or_invalid_wallet_has_no_owner() {
        let dir = test_dir::use_temp("invalid-owner");
        assert!(current_root_owner().is_err());
        fs::write(dir.0.join("wallet.enc"), "{").unwrap();
        assert!(current_root_owner().is_err());
        let mut w = wallet();
        w.address.clear();
        storage::write_encrypted(&w).unwrap();
        assert!(current_root_owner().is_err());
    }
}
