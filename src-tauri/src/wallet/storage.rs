// 암호화 지갑 파일(~/.jigap/wallet.enc) 직렬화 저장·읽기, v2→v3 KDF 업그레이드 및 서명자 잠금 해제.

use super::crypto::{decrypt_wallet, encrypt_wallet};
use super::{pinned_account_index, EncryptedWallet};
use crate::i18n::tf;
use crate::store::jigap_dir;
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
/// 잠금 보유 중 `unlock_signer` 를 호출하면 KDF 업그레이드와 교착되므로 금지한다.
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

/// 새 지갑 파일을 생성한다(`NotDurable` 은 파일이 제자리에 있으므로 성공 처리).
pub(super) fn create_encrypted(w: &EncryptedWallet) -> Result<(), String> {
    match create_encrypted_strict(w) {
        Ok(()) | Err(crate::store::DurableError::NotDurable(_)) => Ok(()),
        Err(crate::store::DurableError::NotWritten(e)) => Err(e),
    }
}

fn write_wallet_file(w: &EncryptedWallet, replace: bool) -> Result<(), crate::store::DurableError> {
    let json = serde_json::to_string_pretty(w).map_err(|e| {
        crate::store::DurableError::NotWritten(tf!(
            "직렬화 실패: {e}",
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
            "지갑 파일 읽기 실패: {e}",
            "Couldn't read the wallet file: {e}"
        )
    })?;
    serde_json::from_str(&data).map_err(|e| {
        tf!(
            "지갑 파일 파싱 실패: {e}",
            "Couldn't parse the wallet file: {e}"
        )
    })
}

/// v2 지갑을 v3 KDF 파라미터로 재암호화한 사본을 만든다(이미 v3 이면 None, 메타데이터 보존).
pub(super) fn upgraded_wallet(
    w: &EncryptedWallet,
    phrase: &str,
    password: &str,
) -> Option<EncryptedWallet> {
    if w.version >= 3 {
        return None;
    }
    let mut nw = encrypt_wallet(phrase, &w.address, password).ok()?;
    nw.backed_up = w.backed_up;
    nw.accounts = w.accounts.clone();
    nw.active = w.active;
    Some(nw)
}

/// 잠금 해제 성공 시 v2 지갑을 v3 로 지연 업그레이드한다(부가 작업이므로 실패는 무시).
/// KDF 연산은 잠금 밖에서 수행하고, 쓰기 직전 잠금 안에서 최신 파일을 다시 읽어 메타데이터 경합을 막는다.
pub(crate) fn maybe_upgrade_kdf(w: &EncryptedWallet, phrase: &str, password: &str) {
    let Some(nw) = upgraded_wallet(w, phrase, password) else {
        return;
    };
    let _g = wallet_guard();
    let Ok(latest) = read_encrypted() else {
        return;
    };
    if let Some(nw) = carry_metadata(nw, w, &latest) {
        let _ = write_encrypted(&nw);
    }
}

/// 업그레이드 시작 시점과 동일한 v2 암호문일 때만 최신 메타데이터를 병합한다.
pub(super) fn carry_metadata(
    mut nw: EncryptedWallet,
    started: &EncryptedWallet,
    latest: &EncryptedWallet,
) -> Option<EncryptedWallet> {
    if latest.version >= 3 || latest.ciphertext != started.ciphertext {
        return None;
    }
    nw.backed_up = latest.backed_up;
    nw.accounts = latest.accounts.clone();
    nw.active = latest.active;
    Some(nw)
}

/// 비밀번호로 복호화해 활성 계정(고정값 우선)의 서명자를 반환한다. 성공 시 v2 파일은 v3 로 업그레이드한다.
pub(crate) fn unlock_signer(
    password: &str,
) -> Result<(crate::policy::WalletOwner, PrivateKeySigner), String> {
    let w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, password)?;
    let index = pinned_account_index().unwrap_or_else(|| w.active_account().index);
    let verified = super::identity::verify_encrypted_and_derive(&phrase, &w, index)?;
    maybe_upgrade_kdf(&w, &phrase, password);
    Ok(verified)
}
