// 암호화 지갑 파일(~/.jigap/wallet.enc) 직렬화 저장·읽기, v4 보호 업그레이드 및 서명자 잠금 해제.

use super::crypto::decrypt_protected;
use super::protection::VerifiedSigners;
use super::{pinned_account_index, EncryptedWallet};
use crate::i18n::tf;
use crate::store::jigap_dir;
#[cfg(test)]
use alloy::signers::local::PrivateKeySigner;
use std::fs;
use std::path::PathBuf;

pub(super) fn enc_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.enc"))
}

pub(super) fn legacy_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.json"))
}

/// wallet.enc 의 읽기-수정-쓰기를 직렬화하는 프로세스 내 잠금(MCP 는 읽기 전용).
/// Argon2 연산은 이 잠금을 얻기 전에 마친다.
static WALLET_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn wallet_guard() -> std::sync::MutexGuard<'static, ()> {
    WALLET_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 암호화된 지갑을 원자적·내구성 있게 저장한다(소유자 전용 권한).
/// 파일 자체는 동기화됐으나 디렉터리 fsync 만 실패한 경우(`NotDurable`) 한 번 재시도하고 성공으로 처리한다.
/// 평문 원본 삭제처럼 완전한 내구성이 필수인 경로는 `write_encrypted_strict` / `create_encrypted_strict` 를 쓴다.
pub(super) fn write_encrypted(w: &EncryptedWallet) -> Result<(), String> {
    match write_encrypted_strict(w) {
        Ok(()) => Ok(()),
        Err(crate::store::DurableError::NotDurable(e)) => {
            let again = enc_path()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .map(|d| fs::File::open(d).and_then(|f| f.sync_all()).is_ok())
                .unwrap_or(false);
            if !again {
                eprintln!("[wallet] wallet.enc 디렉터리 동기화 실패(파일은 제자리): {e}");
            }
            Ok(())
        }
        Err(crate::store::DurableError::NotWritten(e)) => Err(e),
    }
}

fn write_encrypted_strict(w: &EncryptedWallet) -> Result<(), crate::store::DurableError> {
    write_wallet_file(w, true)
}

/// 새 지갑 파일을 생성한다. 이미 wallet.enc 가 있으면 덮어쓰지 않고 실패한다.
pub(super) fn create_encrypted_strict(
    w: &EncryptedWallet,
) -> Result<(), crate::store::DurableError> {
    write_wallet_file(w, false)
}

/// 새 파일은 디렉터리 동기화를 한 번 더 시도한다.
pub(super) fn create_encrypted(w: &EncryptedWallet) -> Result<(), String> {
    match create_encrypted_strict(w) {
        Ok(()) => Ok(()),
        Err(crate::store::DurableError::NotDurable(e)) => fs::File::open(jigap_dir()?)
            .and_then(|f| f.sync_all())
            .map_err(|_| e),
        Err(crate::store::DurableError::NotWritten(e)) => Err(e),
    }
}

fn write_wallet_file(w: &EncryptedWallet, replace: bool) -> Result<(), crate::store::DurableError> {
    let json = serde_json::to_string_pretty(w).map_err(|e| {
        crate::store::DurableError::NotWritten(tf!(
            "지갑을 변환하지 못했습니다: {e}",
            "Couldn't serialize the wallet: {e}"
        ))
    })?;
    let path = enc_path().map_err(crate::store::DurableError::NotWritten)?;
    if replace {
        crate::store::write_atomic_durable(&path, json.as_bytes())
    } else {
        crate::store::create_durable(&path, json.as_bytes())
    }
}

pub(crate) fn read_encrypted() -> Result<EncryptedWallet, String> {
    let data = fs::read_to_string(enc_path()?).map_err(|e| {
        tf!(
            "지갑 파일을 읽지 못했습니다: {e}",
            "Couldn't read the wallet file: {e}"
        )
    })?;
    let w: EncryptedWallet = serde_json::from_str(&data).map_err(|e| {
        tf!(
            "지갑 파일을 해석하지 못했습니다: {e}",
            "Couldn't parse the wallet file: {e}"
        )
    })?;
    w.protection()?;
    Ok(w)
}

/// 재암호화는 잠금 밖에서 끝낸다. 쓰기 직전에는 같은 암호문의 최신 메타데이터를 병합한다.
pub(crate) fn upgrade_to_v4_strict(
    started: &EncryptedWallet,
    prepared: EncryptedWallet,
    phrase: &str,
) -> Result<EncryptedWallet, String> {
    let _g = wallet_guard();
    let latest = read_encrypted()?;
    super::identity::verify_encrypted_and_derive(phrase, &latest, 0)?;
    let mut new = carry_metadata(prepared, started, &latest).ok_or(crate::seal::STALE)?;
    new.derive_and_sign_accounts(phrase)?;
    crate::seal::durable(write_encrypted_strict(&new))?;
    if read_encrypted()?.fingerprint() != new.fingerprint() {
        return Err(crate::seal::STALE.into());
    }
    Ok(new)
}

pub(super) fn carry_metadata(
    mut nw: EncryptedWallet,
    started: &EncryptedWallet,
    latest: &EncryptedWallet,
) -> Option<EncryptedWallet> {
    if latest.fingerprint() != started.fingerprint() || nw.address != started.address {
        return None;
    }
    nw.backed_up = latest.backed_up;
    nw.accounts = latest.accounts.clone();
    nw.active = latest.active;
    Some(nw)
}

// 공존 상태에서는 복호화해 대조한 암호문만 갱신하고 이전 쓰기의 내구성도 다시 확인한다.
pub(super) fn resume_migration(
    wallet: &EncryptedWallet,
    phrase: &str,
    password: &str,
) -> Result<EncryptedWallet, String> {
    if wallet.protection()? == super::protection::WalletProtection::Legacy {
        let prepared = super::crypto::encrypt_wallet(phrase, &wallet.address, password)?;
        let upgraded = upgrade_to_v4_strict(wallet, prepared, phrase)?;
        let saved = read_encrypted()?;
        if upgraded.fingerprint() != saved.fingerprint()
            || decrypt_protected(&saved, password)?.phrase.as_str() != phrase
        {
            return Err(super::protection::damaged());
        }
        return Ok(saved);
    }
    let _guard = wallet_guard();
    let mut latest = read_encrypted()?;
    if latest.fingerprint() != wallet.fingerprint() {
        return Err(crate::seal::STALE.into());
    }
    latest.derive_and_sign_accounts(phrase)?;
    crate::seal::durable(write_encrypted_strict(&latest))?;
    Ok(latest)
}

pub(crate) fn unlock_verified(password: &str) -> Result<VerifiedSigners, String> {
    let w = read_encrypted()?;
    let decrypted = decrypt_protected(&w, password)?;
    let index = pinned_account_index().unwrap_or_else(|| w.active_account().index);
    w.signers(&decrypted.phrase, index)
}

#[cfg(test)]
pub(crate) fn unlock_signer(
    password: &str,
) -> Result<(crate::policy::WalletOwner, PrivateKeySigner), String> {
    let keys = unlock_verified(password)?;
    Ok((keys.owner, keys.payment))
}
