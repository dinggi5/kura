// 지갑 키 관리 — 니모닉 생성·HD 계정 파생(m/44'/60'/0'/0/{n})·암호화(Argon2id + AES-256-GCM).
// 키는 ~/.jigap/wallet.enc 에 암호화 저장하며, 공개 정보인 주소·계정 목록만 평문으로 둔다.
// 구버전 평문 wallet.json 은 최초 1회 암호화 마이그레이션 후 삭제한다.

use crate::i18n::{tf, ts};
use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use alloy::signers::local::{
    coins_bip39::{English, Mnemonic},
    MnemonicBuilder, PrivateKeySigner,
};
use argon2::Argon2;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use zeroize::Zeroizing;

use crate::chain::chain_file;
use crate::policy;
use crate::store::jigap_dir;

/// 계정 라벨 최대 글자 수.
const LABEL_MAX_CHARS: usize = 24;

/// wallet.enc v3의 Argon2id 설정. 메모리와 반복 횟수는 RFC 9106 §4의
/// 메모리 제약 환경 권장값을 따르며 병렬도는 1로 설정한다.
const KDF_M_V3: u32 = 65536; // KiB = 64 MiB
const KDF_T_V3: u32 = 3;
const KDF_P_V3: u32 = 1;

/// v2 파일 호환용 기본 파라미터(19 MiB / t=2 / p=1). kdf 필드가 없는 기존 파일 복호화에 사용한다.
const KDF_M_V2: u32 = 19_456;
const KDF_T_V2: u32 = 2;
const KDF_P_V2: u32 = 1;

/// 파일에서 읽은 KDF 파라미터 상한(과도한 메모리 할당·DoS 방지).
const KDF_M_MAX: u32 = 262_144; // KiB = 256 MiB
const KDF_T_MAX: u32 = 10;
const KDF_P_MAX: u32 = 4;

fn default_kdf_m() -> u32 {
    KDF_M_V2
}
fn default_kdf_t() -> u32 {
    KDF_T_V2
}
fn default_kdf_p() -> u32 {
    KDF_P_V2
}

/// 프론트로 전달하는 지갑 정보(비밀 정보 제외).
#[derive(Serialize)]
pub(crate) struct WalletInfo {
    address: String,
}

/// HD 파생 계정 정보(MCP 와 동일한 `shared/policy.rs` 타입).
pub(crate) use crate::policy::Account;

/// 지갑 파일 상태("encrypted" | "legacy" | "none").
#[derive(Serialize)]
pub(crate) struct WalletStatus {
    state: String,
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
    get_wallet_status()
        .map(|s| s.state != "encrypted")
        .unwrap_or(true)
}

/// 암호화된 지갑 파일(v2/v3). 주소와 계정 목록만 평문으로 두고 니모닉은 암호화한다.
/// v2 파일은 serde 기본값으로 복호화한 뒤 잠금 해제 성공 시 v3 로 재암호화한다.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct EncryptedWallet {
    version: u32,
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

fn enc_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.enc"))
}

fn legacy_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.json"))
}

/// 니모닉에서 표준 BIP-44 경로(m/44'/60'/0'/0/{index})로 계정 서명자를 파생한다.
pub(crate) fn signer_for_account(phrase: &str, index: u32) -> Result<PrivateKeySigner, String> {
    MnemonicBuilder::<English>::default()
        .phrase(phrase)
        .index(index)
        .and_then(|b| b.build())
        .map_err(|e| {
            tf!(
                "니모닉에서 키 파생 실패: {e}",
                "Couldn't derive the key from the recovery phrase: {e}"
            )
        })
}

/// 니모닉에서 계정 0 서명자를 파생한다.
pub(crate) fn signer_from_phrase(phrase: &str) -> Result<PrivateKeySigner, String> {
    signer_for_account(phrase, 0)
}

/// 니모닉에서 계정 0 EVM 주소(EIP-55 체크섬)를 파생한다.
fn derive_address(phrase: &str) -> Result<String, String> {
    Ok(signer_from_phrase(phrase)?.address().to_string())
}

tokio::task_local! {
    /// 단일 송금·서명·승인 작업 동안 고정되는 계정 인덱스.
    /// 작업 도중 사용자가 계정을 전환해도 서명 키와 내역 파일이 요청 계정에 고정된다.
    static PINNED_ACCOUNT: u32;
}

/// 비동기 작업 동안 계정 인덱스를 고정해 실행한다.
pub(crate) async fn with_pinned_account<F: std::future::Future>(index: u32, fut: F) -> F::Output {
    PINNED_ACCOUNT.scope(index, fut).await
}

/// 현재 작업의 대상 계정 인덱스(고정값 우선, 없으면 wallet.enc 활성 계정, 실패 시 0).
pub(crate) fn active_account_index() -> u32 {
    if let Ok(i) = PINNED_ACCOUNT.try_with(|i| *i) {
        return i;
    }
    read_encrypted()
        .map(|w| w.active_account().index)
        .unwrap_or(0)
}

/// 활성 계정(고정값 우선) 정보를 반환한다. 고정 인덱스가 지갑에 없으면 오류를 반환한다.
pub(crate) fn active_account() -> Result<Account, String> {
    let w = read_encrypted()?;
    let index = PINNED_ACCOUNT
        .try_with(|i| *i)
        .unwrap_or_else(|_| w.active_account().index);
    w.accounts()
        .into_iter()
        .find(|a| a.index == index)
        .ok_or_else(|| {
            ts!(
                "이 지갑에 없는 계정이에요",
                "That account doesn't exist in this wallet"
            )
            .to_string()
        })
}

/// 계정별로 분리되는 데이터 파일 이름(현재 내역 파일만 분리).
/// 계정 0 은 기존 이름을 유지하고 그 외는 `-a{n}` 접미를 붙인다(MCP 와 동일한 규칙).
/// 한도 장부와 신뢰 주소는 계정 추가로 가드레일이 우회되지 않도록 계정 공용으로 둔다.
pub(crate) fn account_file(stem: &str) -> String {
    account_file_name(&chain_file(stem), active_account_index())
}

/// `account_file` 의 순수 파일명 생성 규칙(MCP 와 공용).
pub(crate) use crate::policy::account_file_name;

/// 비밀번호·솔트·Argon2id 파라미터로 32바이트 대칭키를 유도한다.
/// 반환값을 `Zeroizing` 으로 감싸 모든 종료 경로에서 메모리를 0으로 지운다.
fn derive_key(
    password: &str,
    salt: &[u8],
    m: u32,
    t: u32,
    p: u32,
) -> Result<Zeroizing<[u8; 32]>, String> {
    use argon2::{Algorithm, Params, Version};
    // 비정상적으로 큰 KDF 파라미터로 인한 과다 할당·OOM 을 방지한다.
    if m > KDF_M_MAX || t > KDF_T_MAX || p > KDF_P_MAX {
        return Err(ts!(
            "지갑 파일의 암호 설정이 비정상적으로 커요. 파일이 손상됐을 수 있습니다 — 복구 문구로 복원하세요.",
            "The wallet file's key-derivation settings are abnormally large. The file may be damaged — restore from your recovery phrase."
        )
        .into());
    }
    let params = Params::new(m, t, p, Some(32)).map_err(|e| {
        tf!(
            "KDF 파라미터 오류: {e}",
            "Key-derivation parameters are invalid: {e}"
        )
    })?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut *key)
        .map_err(|e| tf!("키 유도 실패: {e}", "Couldn't derive the key: {e}"))?;
    Ok(key)
}

/// 지정한 버전·KDF 파라미터로 니모닉을 AES-256-GCM 암호화한다.
fn encrypt_with(
    phrase: &str,
    address: &str,
    password: &str,
    version: u32,
    m: u32,
    t: u32,
    p: u32,
) -> Result<EncryptedWallet, String> {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);

    let key = derive_key(password, &salt, m, t, p)?;
    let cipher = Aes256Gcm::new_from_slice(&*key)
        .map_err(|e| tf!("암호기 생성 실패: {e}", "Couldn't set up encryption: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, phrase.as_bytes())
        .map_err(|e| tf!("암호화 실패: {e}", "Encryption failed: {e}"))?;

    Ok(EncryptedWallet {
        version,
        address: address.to_string(),
        salt: B64.encode(salt),
        nonce: B64.encode(nonce_bytes),
        ciphertext: B64.encode(ciphertext),
        backed_up: false,
        kdf_m: m,
        kdf_t: t,
        kdf_p: p,
        accounts: Vec::new(),
        active: 0,
    })
}

/// 니모닉을 최신 형식(v3, 강화 KDF)으로 암호화한다.
fn encrypt_wallet(phrase: &str, address: &str, password: &str) -> Result<EncryptedWallet, String> {
    encrypt_with(phrase, address, password, 3, KDF_M_V3, KDF_T_V3, KDF_P_V3)
}

/// 암호화된 지갑에서 니모닉을 복호화한다(`Zeroizing` 반환으로 드랍 시 메모리 0 초기화).
pub(crate) fn decrypt_wallet(
    w: &EncryptedWallet,
    password: &str,
) -> Result<Zeroizing<String>, String> {
    let salt = B64
        .decode(&w.salt)
        .map_err(|e| tf!("솔트 디코드 실패: {e}", "Couldn't decode the salt: {e}"))?;
    let nonce_bytes = B64
        .decode(&w.nonce)
        .map_err(|e| tf!("논스 디코드 실패: {e}", "Couldn't decode the nonce: {e}"))?;
    let ciphertext = B64.decode(&w.ciphertext).map_err(|e| {
        tf!(
            "암호문 디코드 실패: {e}",
            "Couldn't decode the ciphertext: {e}"
        )
    })?;

    // 파일에 기록된 파라미터로 키 유도(v2 파일은 serde 기본값 사용).
    let key = derive_key(password, &salt, w.kdf_m, w.kdf_t, w.kdf_p)?;
    let cipher = Aes256Gcm::new_from_slice(&*key)
        .map_err(|e| tf!("암호기 생성 실패: {e}", "Couldn't set up encryption: {e}"))?;
    // `Nonce::from_slice` 는 길이가 12 가 아니면 패닉하므로 먼저 검증한다.
    if nonce_bytes.len() != 12 {
        return Err(ts!(
            "지갑 파일이 손상됐어요(논스 길이).",
            "The wallet file is damaged (nonce length)."
        )
        .into());
    }
    let nonce = Nonce::from_slice(&nonce_bytes);
    let plaintext = cipher.decrypt(nonce, ciphertext.as_ref()).map_err(|_| {
        ts!("비밀번호가 올바르지 않습니다", "That password isn't right").to_string()
    })?;

    String::from_utf8(plaintext)
        .map(Zeroizing::new)
        .map_err(|e| {
            tf!(
                "복호화 데이터 손상: {e}",
                "The decrypted data is damaged: {e}"
            )
        })
}

/// wallet.enc 의 읽기-수정-쓰기를 직렬화하는 프로세스 내 잠금(MCP 는 읽기 전용).
/// 잠금 보유 중 `unlock_signer` 를 호출하면 KDF 업그레이드와 교착되므로 금지한다.
static WALLET_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn wallet_guard() -> std::sync::MutexGuard<'static, ()> {
    WALLET_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 암호화된 지갑을 원자적·내구성 있게 저장한다(소유자 전용 권한).
/// 파일 자체는 동기화됐으나 디렉터리 fsync 만 실패한 경우(`NotDurable`) 한 번 재시도하고 성공으로 처리한다.
/// 평문 원본 삭제처럼 완전한 내구성이 필수인 경로는 `write_encrypted_strict` / `create_encrypted_strict` 를 쓴다.
fn write_encrypted(w: &EncryptedWallet) -> Result<(), String> {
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
fn create_encrypted_strict(w: &EncryptedWallet) -> Result<(), crate::store::DurableError> {
    write_wallet_file(w, false)
}

/// 새 지갑 파일을 생성한다(`NotDurable` 은 파일이 제자리에 있으므로 성공 처리).
fn create_encrypted(w: &EncryptedWallet) -> Result<(), String> {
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
fn upgraded_wallet(w: &EncryptedWallet, phrase: &str, password: &str) -> Option<EncryptedWallet> {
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
fn carry_metadata(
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
pub(crate) fn unlock_signer(password: &str) -> Result<PrivateKeySigner, String> {
    let w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, password)?;
    maybe_upgrade_kdf(&w, &phrase, password);
    let index = PINNED_ACCOUNT
        .try_with(|i| *i)
        .unwrap_or_else(|_| w.active_account().index);
    signer_for_account(&phrase, index)
}

/// 활성 계정 기준 `WalletStatus` 응답을 구성한다.
fn status_of(w: &EncryptedWallet) -> WalletStatus {
    let active = w.active_account();
    WalletStatus {
        state: "encrypted".into(),
        address: Some(active.address),
        backed_up: w.backed_up,
        accounts: w.accounts(),
        active: active.index,
    }
}

/// 지갑 상태를 반환한다(공개 정보만 포함, 비밀번호 불필요).
#[tauri::command]
pub(crate) fn get_wallet_status() -> Result<WalletStatus, String> {
    if enc_path()?.exists() {
        let w = read_encrypted()?;
        return Ok(status_of(&w));
    }
    if legacy_path()?.exists() {
        let data = fs::read_to_string(legacy_path()?).map_err(|e| {
            tf!(
                "지갑 파일 읽기 실패: {e}",
                "Couldn't read the wallet file: {e}"
            )
        })?;
        let lw: LegacyWallet = serde_json::from_str(&data).map_err(|e| {
            tf!(
                "지갑 파일 파싱 실패: {e}",
                "Couldn't parse the wallet file: {e}"
            )
        })?;
        return Ok(WalletStatus {
            state: "legacy".into(),
            address: Some(lw.address),
            backed_up: false,
            accounts: Vec::new(),
            active: 0,
        });
    }
    Ok(WalletStatus {
        state: "none".into(),
        address: None,
        backed_up: false,
        accounts: Vec::new(),
        active: 0,
    })
}

/// 승인 대기 중인 결제 요청이 있으면 계정 전환·추가를 차단한다.
/// 단, 전환 경합으로 어긋난 요청의 각인 계정(`target`)으로 복귀하는 전환은 허용한다.
fn ensure_no_pending_payment(target: Option<u32>) -> Result<(), String> {
    if let Some(req) = crate::ipc::live_request() {
        if target != Some(crate::ipc::request_account_index(&req)) {
            return Err(ts!(
                "승인 대기 중인 결제가 있어요. 먼저 처리한 뒤 계정을 바꾸세요.",
                "A payment is waiting for approval. Handle it first, then switch accounts."
            )
            .into());
        }
    }
    Ok(())
}

/// 다음 HD 인덱스(최대 인덱스 + 1)로 새 계정을 파생하고 활성 계정으로 전환한다.
#[tauri::command]
pub(crate) fn add_account(password: String) -> Result<WalletStatus, String> {
    let password = Zeroizing::new(password);
    let _g = wallet_guard();
    ensure_no_pending_payment(None)?;
    let mut w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, &password)?;
    let list = w.accounts();
    let next = list.iter().map(|a| a.index).max().unwrap_or(0) + 1;
    let address = signer_for_account(&phrase, next)?.address().to_string();
    // 구버전 파일의 accounts 에는 계정 0 이 없을 수 있으므로 정규화 목록을 기준으로 갱신한다.
    let mut accounts = list;
    accounts.push(Account {
        index: next,
        address,
        label: String::new(),
    });
    w.accounts = accounts;
    // KDF 복호화 중 MCP 요청이 도착했을 수 있으므로 활성 전환 직전에 한 번 더 확인한다.
    ensure_no_pending_payment(None)?;
    w.active = next;
    write_encrypted(&w)?;
    Ok(status_of(&w))
}

/// 활성 계정을 변경한다(존재하지 않는 인덱스는 거부).
#[tauri::command]
pub(crate) fn switch_account(index: u32) -> Result<WalletStatus, String> {
    let _g = wallet_guard();
    ensure_no_pending_payment(Some(index))?;
    let mut w = read_encrypted()?;
    if !w.accounts().iter().any(|a| a.index == index) {
        return Err(ts!(
            "이 지갑에 없는 계정이에요",
            "That account doesn't exist in this wallet"
        )
        .into());
    }
    if w.active != index {
        w.active = index;
        write_encrypted(&w)?;
    }
    Ok(status_of(&w))
}

/// 계정 라벨의 앞뒤 공백·제어 문자를 제거하고 최대 길이로 자른다.
fn clean_label(label: &str) -> String {
    label
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(LABEL_MAX_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// 계정 라벨을 변경한다(빈 값은 기본 표시명 사용).
#[tauri::command]
pub(crate) fn rename_account(index: u32, label: String) -> Result<WalletStatus, String> {
    let _g = wallet_guard();
    let mut w = read_encrypted()?;
    let mut accounts = w.accounts();
    let Some(a) = accounts.iter_mut().find(|a| a.index == index) else {
        return Err(ts!(
            "이 지갑에 없는 계정이에요",
            "That account doesn't exist in this wallet"
        )
        .into());
    };
    a.label = clean_label(&label);
    w.accounts = accounts;
    write_encrypted(&w)?;
    Ok(status_of(&w))
}

/// 새 12단어 니모닉을 생성하고 암호화 저장한다.
#[tauri::command]
pub(crate) fn create_wallet(password: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let _g = wallet_guard();
    if enc_path()?.exists() {
        return Err(ts!("이미 지갑이 있습니다", "A wallet already exists").into());
    }
    let mut rng = rand::thread_rng();
    let mnemonic = Mnemonic::<English>::new_with_count(&mut rng, 12).map_err(|e| {
        tf!(
            "니모닉 생성 실패: {e}",
            "Couldn't generate a recovery phrase: {e}"
        )
    })?;
    let phrase = Zeroizing::new(mnemonic.to_phrase());
    let address = derive_address(&phrase)?;

    let w = encrypt_wallet(&phrase, &address, &password)?;
    create_encrypted(&w)?;

    Ok(WalletInfo { address })
}

/// 구버전 평문 wallet.json 을 암호화 지갑으로 마이그레이션한 뒤 평문 파일을 삭제한다.
#[tauri::command]
pub(crate) fn migrate_wallet(password: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let _g = wallet_guard();
    if enc_path()?.exists() {
        return Err(ts!(
            "이미 암호화된 지갑이 있습니다",
            "An encrypted wallet already exists"
        )
        .into());
    }
    let legacy = legacy_path()?;
    let data = fs::read_to_string(&legacy).map_err(|e| {
        tf!(
            "기존 지갑 읽기 실패: {e}",
            "Couldn't read the existing wallet: {e}"
        )
    })?;
    let lw: LegacyWallet = serde_json::from_str(&data).map_err(|e| {
        tf!(
            "기존 지갑 파싱 실패: {e}",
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

    let w = encrypt_wallet(&mnemonic, &derived, &password)?;
    // 평문 원본은 유일한 사본일 수 있으므로 암호화본의 디스크 동기화 및 복호화 검증이 끝난 뒤에만 삭제한다.
    create_encrypted_strict(&w).map_err(|e| match e {
        crate::store::DurableError::NotWritten(e) | crate::store::DurableError::NotDurable(e) => e,
    })?;
    let back = read_encrypted()?;
    let again = decrypt_wallet(&back, &password)?;
    if *again != *mnemonic {
        return Err(ts!(
            "암호화한 지갑을 다시 확인하지 못해 기존 파일을 남겼어요",
            "Couldn't verify the encrypted wallet, so the existing file was kept"
        )
        .into());
    }

    fs::remove_file(&legacy).map_err(|e| {
        tf!(
            "기존 평문 파일 삭제 실패: {e}",
            "Couldn't delete the old unencrypted file: {e}"
        )
    })?;

    Ok(WalletInfo { address: derived })
}

/// 복구 문구의 공백·줄바꿈을 단일 공백으로 정규화하고 ASCII 소문자로 변환한다.
/// 중간 힙 사본이 제로화 없이 남지 않도록 입력 길이만큼 사전 할당한 `Zeroizing<String>` 에 직접 쌓는다.
fn normalize_mnemonic(phrase: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(phrase.len()));
    for word in phrase.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        for c in word.chars() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// 가져온 복구 문구를 검증·정규화해 `backed_up = true` 인 암호화 지갑을 생성한다.
fn build_imported_wallet(phrase: &str, password: &str) -> Result<EncryptedWallet, String> {
    let normalized = normalize_mnemonic(phrase);
    let count = normalized.split_whitespace().count();
    if !matches!(count, 12 | 15 | 18 | 21 | 24) {
        return Err(tf!(
            "복구 문구는 12·15·18·21·24단어 중 하나여야 해요 (지금 {count}개)",
            "A recovery phrase has 12, 15, 18, 21, or 24 words (this one has {count})"
        ));
    }
    // BIP-39 단어·체크섬 검증 및 주소 파생(내부 파생 에러 문구는 노출하지 않는다).
    let address = derive_address(&normalized).map_err(|_| {
        ts!(
            "복구 문구가 올바르지 않아요. 단어와 순서를 다시 확인해주세요.",
            "That recovery phrase isn't valid. Check the words and their order."
        )
        .to_string()
    })?;

    let mut w = encrypt_wallet(&normalized, &address, password)?;
    w.backed_up = true;
    Ok(w)
}

/// 기존 BIP-39 복구 문구를 가져와 암호화 저장한다(기존 wallet.enc 가 있으면 덮어쓰지 않고 거부).
#[tauri::command]
pub(crate) fn import_wallet(password: String, phrase: String) -> Result<WalletInfo, String> {
    let password = Zeroizing::new(password);
    let phrase = Zeroizing::new(phrase);
    let _g = wallet_guard();
    if enc_path()?.exists() {
        return Err(ts!("이미 지갑이 있습니다", "A wallet already exists").into());
    }
    let w = build_imported_wallet(&phrase, &password)?;
    let address = w.address.clone();
    create_encrypted(&w)?;
    Ok(WalletInfo { address })
}

/// 비밀번호로 시드 니모닉을 복호화해 단어 목록으로 반환한다(백업 화면 전용).
#[tauri::command]
pub(crate) fn reveal_mnemonic(password: String) -> Result<Vec<String>, String> {
    let password = Zeroizing::new(password);
    let w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, &password)?;
    Ok(phrase.split_whitespace().map(|s| s.to_string()).collect())
}

/// 시드 백업 완료 상태를 기록한다.
#[tauri::command]
pub(crate) fn mark_backed_up() -> Result<(), String> {
    let _g = wallet_guard();
    let mut w = read_encrypted()?;
    if !w.backed_up {
        w.backed_up = true;
        write_encrypted(&w)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 표준 BIP-39 테스트 벡터의 0번 계정 주소 파생을 검증한다.
    #[test]
    fn derive_known_vector() {
        let phrase = "test test test test test test test test test test test junk";
        let addr = derive_address(phrase).expect("파생 성공");
        assert_eq!(addr, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
    }

    // 새 12단어 니모닉 생성과 주소 파생 왕복을 검증한다.
    #[test]
    fn generate_and_derive_roundtrip() {
        let mut rng = rand::thread_rng();
        let mnemonic = Mnemonic::<English>::new_with_count(&mut rng, 12).expect("니모닉 생성");
        let phrase = mnemonic.to_phrase();
        assert_eq!(phrase.split_whitespace().count(), 12);
        let addr = derive_address(&phrase).expect("파생 성공");
        assert!(addr.starts_with("0x") && addr.len() == 42);
    }

    // 올바른 비밀번호로 암호화·복호화 왕복이 일치한다.
    #[test]
    fn encrypt_decrypt_roundtrip() {
        let phrase = "test test test test test test test test test test test junk";
        let addr = derive_address(phrase).unwrap();
        let w = encrypt_wallet(phrase, &addr, "비밀번호123").expect("암호화");
        let out = decrypt_wallet(&w, "비밀번호123").expect("복호화");
        assert_eq!(out.as_str(), phrase);
    }

    // 틀린 비밀번호는 AES-GCM 인증에 실패한다.
    #[test]
    fn wrong_password_fails() {
        let phrase = "test test test test test test test test test test test junk";
        let addr = derive_address(phrase).unwrap();
        let w = encrypt_wallet(phrase, &addr, "맞는비번").expect("암호화");
        assert!(decrypt_wallet(&w, "틀린비번").is_err());
    }

    // 복호화한 니모닉이 12단어로 정확히 분리된다.
    #[test]
    fn reveal_splits_into_twelve_words() {
        let phrase = "test test test test test test test test test test test junk";
        let addr = derive_address(phrase).unwrap();
        let w = encrypt_wallet(phrase, &addr, "pw").unwrap();
        let words: Vec<String> = decrypt_wallet(&w, "pw")
            .unwrap()
            .split_whitespace()
            .map(String::from)
            .collect();
        assert_eq!(words.len(), 12);
        assert_eq!(words[0], "test");
        assert_eq!(words[11], "junk");
    }

    // 새로 생성한 지갑의 backed_up 기본값은 false 다.
    #[test]
    fn new_wallet_is_not_backed_up() {
        let w = encrypt_wallet("a b c", "0x0", "pw").unwrap();
        assert!(!w.backed_up);
    }

    // backed_up·kdf 필드가 없는 구버전 v2 파일이 v2 기본 KDF 로 로드된다.
    #[test]
    fn legacy_v2_without_backed_up_field_loads() {
        let json =
            r#"{"version":2,"address":"0xabc","salt":"AA==","nonce":"AA==","ciphertext":"AA=="}"#;
        let w: EncryptedWallet = serde_json::from_str(json).expect("파싱 성공");
        assert!(!w.backed_up);
        assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V2, KDF_T_V2, KDF_P_V2));
    }

    // 새 지갑은 v3 와 강화 KDF 파라미터로 암호화된다.
    #[test]
    fn new_wallet_uses_strengthened_kdf() {
        let w = encrypt_wallet("a b c", "0x0", "pw").unwrap();
        assert_eq!(w.version, 3);
        assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V3, KDF_T_V3, KDF_P_V3));
    }

    // kdf 필드가 없는 v2 JSON 이 v2 기본 파라미터로 복호화된다.
    #[test]
    fn real_v2_file_without_kdf_fields_decrypts() {
        let phrase = "test test test test test test test test test test test junk";
        let v2 = encrypt_with(phrase, "0x0", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
        let mut json: serde_json::Value = serde_json::to_value(&v2).unwrap();
        let obj = json.as_object_mut().unwrap();
        obj.remove("kdf_m");
        obj.remove("kdf_t");
        obj.remove("kdf_p");
        let w: EncryptedWallet = serde_json::from_value(json).unwrap();
        assert_eq!(decrypt_wallet(&w, "pw").unwrap().as_str(), phrase);
    }

    // v2→v3 업그레이드는 내용과 backed_up 을 보존하고, 이미 v3 이면 None 을 반환한다.
    #[test]
    fn upgrade_v2_to_v3_preserves_contents() {
        let phrase = "test test test test test test test test test test test junk";
        let mut v2 = encrypt_with(phrase, "0xAddr", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
        v2.backed_up = true;

        let v3 = upgraded_wallet(&v2, phrase, "pw").expect("v2는 업그레이드 대상");
        assert_eq!(v3.version, 3);
        assert_eq!(
            (v3.kdf_m, v3.kdf_t, v3.kdf_p),
            (KDF_M_V3, KDF_T_V3, KDF_P_V3)
        );
        assert_eq!(v3.address, "0xAddr");
        assert!(v3.backed_up);
        assert_eq!(decrypt_wallet(&v3, "pw").unwrap().as_str(), phrase);

        assert!(upgraded_wallet(&v3, phrase, "pw").is_none());
    }

    // KDF 업그레이드 중 변경된 최신 메타데이터를 병합하고, 암호문이 다르거나 이미 v3 이면 건너뛴다.
    #[test]
    fn upgrade_carries_latest_metadata_or_skips() {
        let phrase = "test test test test test test test test test test test junk";
        let v2 = encrypt_with(phrase, "0xAddr", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
        let nw = upgraded_wallet(&v2, phrase, "pw").unwrap();

        let mut latest = v2.clone();
        latest.accounts = vec![
            Account {
                index: 0,
                address: "0xAddr".into(),
                label: String::new(),
            },
            Account {
                index: 1,
                address: "0xB".into(),
                label: String::new(),
            },
        ];
        latest.active = 1;
        latest.backed_up = true;
        let out = carry_metadata(nw.clone(), &v2, &latest).expect("같은 지갑이면 쓴다");
        assert_eq!(out.version, 3);
        assert_eq!(
            (out.accounts.len(), out.active, out.backed_up),
            (2, 1, true)
        );

        let other = encrypt_with(phrase, "0xAddr", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
        assert!(
            carry_metadata(nw.clone(), &v2, &other).is_none(),
            "암호문이 다르면 안 쓴다"
        );
        assert!(
            carry_metadata(nw.clone(), &v2, &nw).is_none(),
            "이미 v3 면 안 쓴다"
        );
    }

    // 복구 문구 정규화가 공백·줄바꿈·대문자를 정리한다.
    #[test]
    fn normalize_collapses_whitespace_and_lowercases() {
        let out = normalize_mnemonic(
            "  TEST   test\ntest\ttest test test test test test test test JUNK ",
        );
        assert_eq!(out.split_whitespace().count(), 12);
        assert_eq!(
            &*out,
            "test test test test test test test test test test test junk"
        );
    }

    // 비정규 복구 문구 가져오기 시 v3 암호화와 backed_up=true 가 적용된다.
    #[test]
    fn import_builds_backed_up_v3_from_messy_phrase() {
        let w = build_imported_wallet(
            "  TEST test\ntest test test test test test test test test junk ",
            "pw",
        )
        .expect("정상 문구");
        assert_eq!(w.version, 3);
        assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V3, KDF_T_V3, KDF_P_V3));
        assert!(w.backed_up);
        assert_eq!(w.address, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
        assert_eq!(
            decrypt_wallet(&w, "pw").unwrap().as_str(),
            "test test test test test test test test test test test junk"
        );
    }

    // 체크섬이 틀린 복구 문구는 거부한다.
    #[test]
    fn import_rejects_bad_checksum() {
        let bad = "abandon abandon abandon abandon abandon abandon \
                   abandon abandon abandon abandon abandon abandon";
        assert!(build_imported_wallet(bad, "pw").is_err());
    }

    // 체크섬이 유효한 표준 0-엔트로피 벡터를 허용한다.
    #[test]
    fn import_accepts_valid_all_zero_vector() {
        let ok = "abandon abandon abandon abandon abandon abandon \
                  abandon abandon abandon abandon abandon about";
        let w = build_imported_wallet(ok, "pw").expect("유효한 표준 벡터");
        assert_eq!(w.address, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
    }

    // 허용되지 않은 단어 수의 복구 문구는 거부한다.
    #[test]
    fn import_rejects_wrong_word_count() {
        assert!(build_imported_wallet("test test test", "pw").is_err());
        assert!(build_imported_wallet("", "pw").is_err());
    }

    // 표준 BIP-44 인덱스(0·1·2)별 주소 파생 순서를 검증한다.
    #[test]
    fn derive_hardhat_accounts_by_index() {
        let phrase = "test test test test test test test test test test test junk";
        let a1 = signer_for_account(phrase, 1).unwrap().address().to_string();
        let a2 = signer_for_account(phrase, 2).unwrap().address().to_string();
        assert_eq!(a1, "0x70997970C51812dc3A010C7d01b50e0d17dc79C8");
        assert_eq!(a2, "0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC");
        assert_eq!(
            signer_for_account(phrase, 0).unwrap().address(),
            signer_from_phrase(phrase).unwrap().address()
        );
    }

    // accounts·active 필드가 없는 구버전 파일이 계정 0 하나로 정규화된다.
    #[test]
    fn legacy_file_normalizes_to_single_account() {
        let json =
            r#"{"version":3,"address":"0xAbc","salt":"AA==","nonce":"AA==","ciphertext":"AA=="}"#;
        let w: EncryptedWallet = serde_json::from_str(json).unwrap();
        assert_eq!(
            w.accounts(),
            vec![Account {
                index: 0,
                address: "0xAbc".into(),
                label: String::new()
            }]
        );
        assert_eq!(w.active_account().index, 0);
        assert_eq!(w.active_account().address, "0xAbc");
    }

    // 계정 목록 정렬, 계정 0 주소 정본 우선, 존재하지 않는 active 의 계정 0 폴백을 검증한다.
    #[test]
    fn accounts_sorted_zero_from_address_and_active_fallback() {
        let json = r#"{"version":3,"address":"0xZero","salt":"AA==","nonce":"AA==","ciphertext":"AA==",
            "accounts":[{"index":2,"address":"0xTwo","label":"AI"},{"index":0,"address":"0xStale","label":"나"},{"index":1,"address":"0xOne"}],
            "active":2}"#;
        let w: EncryptedWallet = serde_json::from_str(json).unwrap();
        let list = w.accounts();
        assert_eq!(
            list.iter().map(|a| a.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(list[0].address, "0xZero");
        assert_eq!(list[0].label, "나");
        assert_eq!(list[1].label, "");
        assert_eq!(w.active_account().address, "0xTwo");

        let mut w2 = w;
        w2.active = 9;
        assert_eq!(w2.active_account().index, 0);
    }

    // 작업 내 고정 계정이 파일 설정보다 우선하며 중첩 시 안쪽 값이 적용된다.
    #[tokio::test]
    async fn pinned_account_overrides_file() {
        let got = with_pinned_account(5, async { active_account_index() }).await;
        assert_eq!(got, 5);
        let inner =
            with_pinned_account(5, with_pinned_account(6, async { active_account_index() })).await;
        assert_eq!(inner, 6);
    }

    // 라벨 정리 시 공백·제어 문자 제거 및 최대 길이 제한을 검증한다.
    #[test]
    fn clean_label_trims_and_caps() {
        assert_eq!(
            clean_label(
                "  AI 전용
 "
            ),
            "AI 전용"
        );
        assert_eq!(clean_label(""), "");
        let long = "가".repeat(40);
        assert_eq!(clean_label(&long).chars().count(), LABEL_MAX_CHARS);
    }

    // v2→v3 업그레이드가 계정 목록과 활성 계정을 보존한다.
    #[test]
    fn upgrade_preserves_accounts() {
        let phrase = "test test test test test test test test test test test junk";
        let mut v2 = encrypt_with(phrase, "0xAddr", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
        v2.accounts = vec![Account {
            index: 1,
            address: "0xOne".into(),
            label: "둘째".into(),
        }];
        v2.active = 1;
        let v3 = upgraded_wallet(&v2, phrase, "pw").unwrap();
        assert_eq!(v3.accounts, v2.accounts);
        assert_eq!(v3.active_account().address, "0xOne");
    }

    // 임시 HOME 에서 계정 추가·전환·요청 대조·계정별 내역·정산 교차 반영·대기 중 전환 차단을 통합 검증한다.
    // 프로세스 전역 HOME 을 변경하므로 `--test-threads=1` 로 단독 실행한다.
    #[tokio::test]
    #[ignore = "HOME 을 바꾼다 — 혼자 돌릴 것 (--test-threads=1)"]
    async fn account_flow_in_temp_home() {
        let home = std::env::var("KURA_HARNESS_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("kura-accounts-{}", std::process::id()))
            });
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        assert_eq!(jigap_dir().unwrap(), home.join(".jigap"));

        // 가져오기 -> 계정 0 활성.
        let phrase = "test test test test test test test test test test test junk";
        import_wallet("pw".into(), phrase.into()).unwrap();
        let st = get_wallet_status().unwrap();
        assert_eq!(st.accounts.len(), 1);
        assert_eq!(st.active, 0);
        assert_eq!(
            st.address.as_deref(),
            Some("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266")
        );

        // 틀린 비밀번호로는 계정 추가 거부.
        assert!(add_account("wrong".into()).is_err());

        // 계정 추가 -> 인덱스 1, 2 파생 및 활성 전환.
        let st = add_account("pw".into()).unwrap();
        assert_eq!(st.active, 1);
        assert_eq!(
            st.address.as_deref(),
            Some("0x70997970C51812dc3A010C7d01b50e0d17dc79C8")
        );
        let st = add_account("pw".into()).unwrap();
        assert_eq!(st.active, 2);
        assert_eq!(st.accounts.len(), 3);
        assert_eq!(active_account_index(), 2);

        // 라벨 변경 및 미존재 계정 거부.
        let st = rename_account(1, "  AI 전용 \n".into()).unwrap();
        assert_eq!(st.accounts[1].label, "AI 전용");
        assert!(rename_account(9, "x".into()).is_err());

        // 계정 전환 및 미존재 계정 거부.
        assert!(switch_account(7).is_err());
        let st = switch_account(0).unwrap();
        assert_eq!(st.active, 0);
        assert_eq!(active_account().unwrap().index, 0);

        // 활성 계정 서명자와 고정 계정 서명자 검증.
        assert_eq!(
            unlock_signer("pw").unwrap().address().to_string(),
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
        );
        let pinned = with_pinned_account(1, async {
            unlock_signer("pw").unwrap().address().to_string()
        })
        .await;
        assert_eq!(pinned, "0x70997970C51812dc3A010C7d01b50e0d17dc79C8");

        // 요청 각인 계정 대조 및 미각인(계정 0) 요청 처리.
        let mut req = crate::ipc::PaymentRequest {
            id: "1".into(),
            token: "USDC".into(),
            to: "0x0".into(),
            amount: "1".into(),
            memo: String::new(),
            created: crate::store::now_secs(),
            kind: "transfer".into(),
            resource: String::new(),
            chain_id: 0,
            account: 1,
            from: "0x70997970C51812dc3A010C7d01b50e0d17dc79C8".into(),
            agent: None,
            lease: false,
        };
        assert!(crate::ipc::ensure_request_account(&req).is_err());
        switch_account(1).unwrap();
        assert!(crate::ipc::ensure_request_account(&req).is_ok());
        req.account = 2;
        assert!(crate::ipc::ensure_request_account(&req).is_err());
        req.account = 1;
        req.from = String::new();
        switch_account(0).unwrap();
        assert!(crate::ipc::ensure_request_account(&req).is_ok());
        assert_eq!(crate::ipc::request_account_index(&req), 0);
        switch_account(2).unwrap();
        assert!(crate::ipc::ensure_request_account(&req).is_err());
        switch_account(0).unwrap();

        // 계정별 내역 파일 분리.
        with_pinned_account(1, async {
            crate::history::log_attempt("USDC", "0xto", "1", "signed", "0xnonce1");
        })
        .await;
        crate::history::log_attempt("USDC", "0xto", "2", "sent", "0xhash0");
        let dir = home.join(".jigap");
        assert!(dir.join("history-a1.json").exists());
        assert!(dir.join("history.json").exists());
        assert_eq!(crate::history::get_history(None).len(), 1);
        let seen = with_pinned_account(1, async { crate::history::get_history(None).len() }).await;
        assert_eq!(seen, 1);

        // 비활성 계정 서명 건에 대한 x402 정산 교차 반영.
        fs::write(
            dir.join("x402_settlements.json"),
            r#"[{"nonce":"0xnonce1","tx":"0xsettle","success":true}]"#,
        )
        .unwrap();
        assert_eq!(crate::history::apply_x402_settlements(), 1);
        let a1 = fs::read_to_string(dir.join("history-a1.json")).unwrap();
        assert!(
            a1.contains("\"settled\"") && a1.contains("0xsettle"),
            "{a1}"
        );
        assert!(!dir.join("x402_settlements.json").exists());

        // 승인 대기 중 계정 전환 차단 및 각인 계정 복귀 허용.
        switch_account(1).unwrap();
        req.from = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266".into();
        req.account = 0;
        fs::write(
            dir.join("payment_request.json"),
            serde_json::to_string(&req).unwrap(),
        )
        .unwrap();
        assert!(switch_account(2).is_err());
        assert!(add_account("pw".into()).is_err());
        assert!(switch_account(0).is_ok());
        assert!(crate::ipc::ensure_request_account(&req).is_ok());
        assert!(switch_account(1).is_err());
        fs::remove_file(dir.join("payment_request.json")).unwrap();
        assert!(switch_account(1).is_ok());

        // 저장된 wallet.enc 의 평문 메타데이터 및 니모닉 비노출 확인.
        let raw = fs::read_to_string(dir.join("wallet.enc")).unwrap();
        assert!(raw.contains("\"active\": 1"), "{raw}");
        assert!(raw.contains("0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC"));
        assert!(!raw.contains("junk"));

        if std::env::var("KURA_HARNESS_HOME").is_err() {
            let _ = fs::remove_dir_all(&home);
        }
    }

    // --- wallet.enc 저장 실패 경로 ---

    const HARDHAT: &str = "test test test test test test test test test test test junk";

    fn enc_bytes() -> Vec<u8> {
        fs::read(enc_path().unwrap()).unwrap()
    }

    // 재작성 실패(NotWritten) 시 기존 파일을 유지하고, 디렉터리 동기화 실패(NotDurable)는 성공 처리한다.
    #[test]
    fn wallet_enc_rewrite_failures() {
        let _d = crate::store::test_dir::use_temp("wallet-rewrite");
        import_wallet("pw".into(), HARDHAT.into()).unwrap();
        let before = enc_bytes();

        crate::store::fault::next(crate::store::fault::Fail::NotWritten);
        assert!(rename_account(0, "새 이름".into()).is_err());
        assert_eq!(enc_bytes(), before, "못 썼으면 옛 지갑 그대로");

        crate::store::fault::next(crate::store::fault::Fail::NotDurable);
        let st = rename_account(0, "새 이름".into()).expect("동기화만 실패 → 성공");
        assert_eq!(st.accounts[0].label, "새 이름");
        assert_eq!(read_encrypted().unwrap().accounts()[0].label, "새 이름", "제자리에 갔다");
        assert_eq!(decrypt_wallet(&read_encrypted().unwrap(), "pw").unwrap().as_str(), HARDHAT);
    }

    // 새 지갑 생성은 기존 wallet.enc 를 덮어쓰지 않는다.
    #[test]
    fn new_wallet_never_overwrites_wallet_enc() {
        let _d = crate::store::test_dir::use_temp("wallet-create");
        crate::store::fault::next(crate::store::fault::Fail::NotDurable);
        import_wallet("pw".into(), HARDHAT.into()).expect("동기화만 실패 → 성공");
        let first = enc_bytes();

        assert!(create_wallet("other".into()).is_err(), "이미 지갑이 있다");
        assert!(import_wallet("other".into(), HARDHAT.into()).is_err());
        let other = build_imported_wallet(HARDHAT, "other").unwrap();
        let e = create_encrypted(&other).expect_err("확인 뒤 끼어든 경우 — 파일 단계에서 막힌다");
        assert!(e.contains("이미 파일") || e.contains("already exists"), "{e}");
        assert_eq!(enc_bytes(), first, "첫 지갑 그대로");
        assert!(decrypt_wallet(&read_encrypted().unwrap(), "pw").is_ok());
    }

    // 평문 마이그레이션은 암호화본의 디스크 동기화와 복호화 검증이 완료된 뒤에만 원본을 삭제한다.
    #[test]
    fn migrate_keeps_plaintext_unless_encrypted_copy_is_durable() {
        let legacy = format!(
            r#"{{"mnemonic":"{HARDHAT}","address":"0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"}}"#
        );
        for (fail, enc_left) in [
            (crate::store::fault::Fail::NotWritten, false),
            (crate::store::fault::Fail::NotDurable, true),
        ] {
            let _d = crate::store::test_dir::use_temp("wallet-migrate");
            fs::write(legacy_path().unwrap(), &legacy).unwrap();
            crate::store::fault::next(fail);
            assert!(migrate_wallet("pw".into()).is_err(), "{fail:?}");
            assert!(legacy_path().unwrap().exists(), "{fail:?}: 평문 원본을 남긴다");
            assert_eq!(enc_path().unwrap().exists(), enc_left, "{fail:?}");
        }
        let _d = crate::store::test_dir::use_temp("wallet-migrate");
        fs::write(legacy_path().unwrap(), &legacy).unwrap();
        let info = migrate_wallet("pw".into()).unwrap();
        assert_eq!(info.address, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
        assert!(!legacy_path().unwrap().exists(), "확인 뒤에만 지운다");
        assert_eq!(decrypt_wallet(&read_encrypted().unwrap(), "pw").unwrap().as_str(), HARDHAT);
    }

    // 같은 입력이라도 솔트·논스가 매번 달라 암호문이 달라진다.
    #[test]
    fn ciphertext_is_randomized() {
        let phrase = "test test test test test test test test test test test junk";
        let a = encrypt_wallet(phrase, "0x0", "pw").unwrap();
        let b = encrypt_wallet(phrase, "0x0", "pw").unwrap();
        assert_ne!(a.ciphertext, b.ciphertext);
        assert_ne!(a.salt, b.salt);
    }

    // 상한을 초과하는 KDF 파라미터는 메모리 할당 전에 거부한다.
    #[test]
    fn absurd_kdf_cost_is_refused_before_allocating() {
        assert!(derive_key("pw", &[0u8; 16], u32::MAX, 3, 1).is_err());
        assert!(derive_key("pw", &[0u8; 16], KDF_M_V3, u32::MAX, 1).is_err());
        assert!(derive_key("pw", &[0u8; 16], KDF_M_V3, 3, 64).is_err());
        assert!(derive_key("pw", &[0u8; 16], KDF_M_V2, KDF_T_V2, KDF_P_V2).is_ok());
    }
}
