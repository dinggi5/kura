// 지갑 키 관리 — 암호화 지갑 스키마 및 생성·가져오기·마이그레이션·백업 Tauri 커맨드.
// 키는 ~/.kura/wallet.enc 에 암호화 저장하며, 공개 정보인 주소·계정 목록만 평문으로 둔다.
// 암호화·파생(`crypto`), 파일 저장·업그레이드(`storage`), 다중 계정(`accounts`)은 하위 모듈에 둔다.

mod accounts;
mod crypto;
pub(crate) mod identity;
pub(crate) mod protection;
pub(crate) mod storage;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{fixture_legacy_wallet, fixture_wallet};

pub(crate) use crate::policy::{account_file_name, Account};
pub(crate) use accounts::*;
pub(crate) use crypto::{decrypt_protected, decrypt_wallet};
#[cfg(test)]
pub(crate) use storage::unlock_signer;
pub(crate) use storage::upgrade_to_v4_strict;
pub(crate) use storage::{read_encrypted, unlock_verified};

use crate::i18n::{tf, ts};
use crate::policy;
use alloy::signers::local::coins_bip39::{English, Mnemonic};
use crypto::{
    build_imported_wallet, default_kdf_m, default_kdf_p, default_kdf_t, derive_address,
    encrypt_wallet,
};
use serde::{Deserialize, Serialize};
use std::fs;
use storage::{
    create_encrypted, create_encrypted_strict, enc_path, legacy_path, wallet_guard, write_encrypted,
};
use zeroize::Zeroizing;

tokio::task_local! {
    /// 단일 송금·서명·승인 작업 동안 고정되는 계정 인덱스.
    /// 작업 도중 사용자가 계정을 전환해도 서명 키와 내역 파일이 요청 계정에 고정된다.
    static PINNED_ACCOUNT: u32;
}

/// 비동기 작업 동안 계정 인덱스를 고정해 실행한다.
pub(crate) async fn with_pinned_account<F: std::future::Future>(index: u32, fut: F) -> F::Output {
    PINNED_ACCOUNT.scope(index, fut).await
}

/// 현재 태스크에 고정된 계정 인덱스가 있으면 반환한다.
fn pinned_account_index() -> Option<u32> {
    PINNED_ACCOUNT.try_with(|i| *i).ok()
}

/// 프론트로 전달하는 지갑 정보(비밀 정보 제외).
#[derive(Serialize)]
pub(crate) struct WalletInfo {
    address: String,
}

/// 지갑 파일 상태("encrypted" | "legacy" | "none").
#[derive(Serialize)]
pub(crate) struct WalletStatus {
    state: String,
    accounts_verified: bool,
    migration_pending: bool,
    /// 활성 계정의 주소.
    address: Option<String>,
    /// 시드 백업 완료 여부(encrypted 상태에서만 유효).
    backed_up: bool,
    /// 인덱스 순 계정 목록.
    accounts: Vec<Account>,
    /// 활성 계정 파생 인덱스.
    active: u32,
}

/// 암호화 지갑 설정이 필요한지 반환한다. 읽기 실패 시 안내 화면을 띄우도록 보수적으로 true.
pub(crate) fn needs_setup() -> bool {
    enc_path().ok().is_none_or(|p| !policy::path_present(&p)) || read_encrypted().is_err()
}

/// 암호화된 지갑 파일(v2/v3/v4). 주소와 계정 목록만 평문으로 두고 니모닉은 암호화한다.
/// v4에서는 계정 0 주소와 지갑 식별자를 함께 인증한다.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct EncryptedWallet {
    version: u8,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "protection::present_id"
    )]
    pub(crate) wallet_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) accounts_sig: Option<String>,
    pub(crate) address: String,
    salt: String,       // base64
    nonce: String,      // base64
    ciphertext: String, // base64 (암호화된 니모닉)
    /// 시드 백업 완료 여부(구버전 파일 기본 false).
    #[serde(default)]
    backed_up: bool,
    /// Argon2id 파라미터(구버전 v2 파일은 v2 기본값 폴백).
    #[serde(default = "default_kdf_m")]
    kdf_m: u32,
    #[serde(default = "default_kdf_t")]
    kdf_t: u32,
    #[serde(default = "default_kdf_p")]
    kdf_p: u32,
    /// 계정 목록(계정 0 의 주소 정본은 상위 `address` 필드).
    #[serde(default)]
    accounts: Vec<Account>,
    /// 활성 계정의 파생 인덱스(구버전 파일 기본 0).
    #[serde(default)]
    active: u32,
}

impl EncryptedWallet {
    /// 인덱스 순으로 정규화된 계정 목록(MCP 와 같은 `policy::normalize_accounts` 사용).
    pub(crate) fn accounts(&self) -> Vec<Account> {
        policy::normalize_accounts(&self.address, &self.accounts)
    }

    /// 활성 계정. `active` 가 목록에 없으면 계정 0 으로 폴백한다(MCP 와 같은 함수).
    pub(crate) fn active_account(&self) -> Account {
        policy::pick_active(&self.accounts(), self.active)
    }
}

/// 구버전 평문 지갑 형식(v1, 마이그레이션 읽기 전용).
#[derive(Deserialize)]
struct LegacyWallet {
    mnemonic: String,
    address: String,
}

/// 구버전 평문 지갑의 주소만 읽어 상태 조회 중 니모닉을 힙에 복제하지 않는다.
#[derive(Deserialize)]
struct LegacyWalletAddress {
    address: String,
}

/// 활성 계정 기준 `WalletStatus` 응답을 구성한다.
fn status_of(w: &EncryptedWallet) -> WalletStatus {
    let active = w.active_account();
    WalletStatus {
        state: "encrypted".into(),
        accounts_verified: w.accounts_verified() && crate::seal::diff::accounts_seal_verified(w),
        migration_pending: legacy_path().map_or(true, |p| policy::path_present(&p)),
        address: Some(active.address),
        backed_up: w.backed_up,
        accounts: w.accounts(),
        active: active.index,
    }
}

/// 지갑 상태를 반환한다(공개 정보만 포함, 비밀번호 불필요).
#[tauri::command]
pub(crate) fn get_wallet_status() -> Result<WalletStatus, String> {
    if policy::path_present(&enc_path()?) {
        let w = read_encrypted()?;
        return Ok(status_of(&w));
    }
    if policy::path_present(&legacy_path()?) {
        let data = Zeroizing::new(fs::read_to_string(legacy_path()?).map_err(|e| {
            tf!(
                "지갑 파일을 읽지 못했습니다: {e}",
                "Couldn't read the wallet file: {e}"
            )
        })?);
        let lw: LegacyWalletAddress = serde_json::from_str(&data).map_err(|e| {
            tf!(
                "지갑 파일을 해석하지 못했습니다: {e}",
                "Couldn't parse the wallet file: {e}"
            )
        })?;
        return Ok(WalletStatus {
            state: "legacy".into(),
            accounts_verified: false,
            migration_pending: false,
            address: Some(lw.address),
            backed_up: false,
            accounts: Vec::new(),
            active: 0,
        });
    }
    Ok(WalletStatus {
        state: "none".into(),
        accounts_verified: false,
        migration_pending: false,
        address: None,
        backed_up: false,
        accounts: Vec::new(),
        active: 0,
    })
}

fn install(
    w: &EncryptedWallet,
    phrase: &str,
    permit: &crate::finance::FinancePermit<'_>,
) -> Result<(), String> {
    let _seal = crate::seal::write_guard();
    {
        let _wallet = wallet_guard();
        crate::session::clear();
        crate::finance::FINANCE_GATE.bump_wallet_epoch(permit);
        create_encrypted(w)?;
    }
    // 지갑 자체는 이미 저장됐다. 보호 기록 실패는 잠금 상태로 복구 화면에 전달한다.
    if let Err(e) = crate::seal::bootstrap(w, phrase) {
        eprintln!("[wallet] {e}");
    }
    Ok(())
}

/// 새 12단어 니모닉을 생성하고 암호화 저장한다.
#[tauri::command]
pub(crate) fn create_wallet(password: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let permit = crate::finance::wallet_mutation()?;
    if policy::path_present(&enc_path()?) {
        return Err(ts!("이미 지갑이 있습니다", "A wallet already exists").into());
    }
    let mut rng = rand::thread_rng();
    let mnemonic = Mnemonic::<English>::new_with_count(&mut rng, 12).map_err(|e| {
        tf!(
            "복구 문구를 만들지 못했습니다: {e}",
            "Couldn't generate a recovery phrase: {e}"
        )
    })?;
    let phrase = Zeroizing::new(mnemonic.to_phrase());
    let address = derive_address(&phrase)?;

    let w = encrypt_wallet(&phrase, &address, &password)?;
    install(&w, &phrase, &permit)?;
    Ok(WalletInfo { address })
}

/// 구버전 평문 wallet.json 을 암호화 지갑으로 마이그레이션한 뒤 평문 파일을 삭제한다.
#[tauri::command]
pub(crate) fn migrate_wallet(password: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let permit = crate::finance::wallet_mutation()?;
    let legacy = legacy_path()?;
    let data = Zeroizing::new(fs::read_to_string(&legacy).map_err(|e| {
        tf!(
            "기존 지갑을 읽지 못했습니다: {e}",
            "Couldn't read the existing wallet: {e}"
        )
    })?);
    let lw: LegacyWallet = serde_json::from_str(&data).map_err(|e| {
        tf!(
            "기존 지갑을 해석하지 못했습니다: {e}",
            "Couldn't parse the existing wallet: {e}"
        )
    })?;
    let mnemonic = Zeroizing::new(lw.mnemonic);

    // 저장된 주소가 니모닉 파생 주소와 일치하는지 확인한다.
    let derived = derive_address(&mnemonic)?;
    if !derived.eq_ignore_ascii_case(&lw.address) {
        return Err(ts!(
            "기존 지갑 파일이 손상되었습니다 (주소 불일치)",
            "The existing wallet file is damaged (address mismatch)"
        )
        .into());
    }

    let resume = policy::path_present(&enc_path()?);
    let w = if resume {
        read_encrypted()?
    } else {
        encrypt_wallet(&mnemonic, &derived, &password)?
    };
    crate::session::clear();
    crate::finance::FINANCE_GATE.bump_wallet_epoch(&permit);
    if !resume {
        let _wallet = wallet_guard();
        crate::seal::durable(create_encrypted_strict(&w))?;
    }
    let mut back = read_encrypted()?;
    if back.fingerprint() != w.fingerprint() {
        return Err(protection::damaged());
    }
    let again = decrypt_wallet(&back, &password)?;
    identity::verify_mnemonic_root(&again, &identity::root_owner_from_encrypted(&back)?)?;
    if *again != *mnemonic {
        return Err(ts!(
            "암호화한 지갑을 다시 확인하지 못해 기존 파일을 남겼습니다",
            "Couldn't verify the encrypted wallet, so the existing file was kept"
        )
        .into());
    }

    if resume {
        back = storage::resume_migration(&back, &again, &password)?;
    }
    let _seal = crate::seal::write_guard();
    let guard = wallet_guard();
    if read_encrypted()?.fingerprint() != back.fingerprint()
        || *Zeroizing::new(fs::read_to_string(&legacy).map_err(|_| protection::damaged())?) != *data
    {
        return Err(protection::damaged());
    }
    fs::remove_file(&legacy).map_err(|e| {
        tf!(
            "암호화하지 않은 기존 파일을 지우지 못했습니다: {e}",
            "Couldn't delete the old unencrypted file: {e}"
        )
    })?;

    drop(guard);
    // 이미 봉인한 지갑은 평문 정리 때문에 기존 정책을 덮어쓰지 않는다.
    if !resume
        || !crate::store::data_dir()?
            .join("seal.json")
            .try_exists()
            .map_err(|_| protection::damaged())?
    {
        if let Err(e) = crate::seal::bootstrap(&back, &again) {
            eprintln!("[wallet] {e}");
        }
    }
    Ok(WalletInfo { address: derived })
}

/// 기존 BIP-39 복구 문구를 가져와 암호화 저장한다(기존 wallet.enc 가 있으면 덮어쓰지 않고 거부).
#[tauri::command]
pub(crate) fn import_wallet(password: String, phrase: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let phrase = Zeroizing::new(phrase);
    let permit = crate::finance::wallet_mutation()?;
    if policy::path_present(&enc_path()?) {
        return Err(ts!("이미 지갑이 있습니다", "A wallet already exists").into());
    }
    let w = build_imported_wallet(&phrase, &password)?;
    let address = w.address.clone();
    install(&w, &crypto::normalize_mnemonic(&phrase), &permit)?;
    Ok(WalletInfo { address })
}

/// 비밀번호로 시드 니모닉을 복호화해 단어 목록으로 반환한다(백업 화면 전용).
#[tauri::command]
pub(crate) fn reveal_mnemonic(password: String) -> Result<Vec<String>, String> {
    let password = Zeroizing::new(password);
    let w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, &password)?;
    identity::verify_mnemonic_root(&phrase, &identity::root_owner_from_encrypted(&w)?)?;
    Ok(phrase.split_whitespace().map(|s| s.to_string()).collect())
}

/// 시드 백업 완료 상태를 기록한다.
#[tauri::command]
pub(crate) fn mark_backed_up() -> Result<(), String> {
    let _permit = crate::finance::wallet_mutation()?;
    let _g = wallet_guard();
    let mut w = read_encrypted()?;
    if !w.backed_up {
        w.backed_up = true;
        write_encrypted(&w)?;
    }
    Ok(())
}
