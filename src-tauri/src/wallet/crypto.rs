// 지갑 암호화·복호화(Argon2id + AES-256-GCM)와 BIP-39/BIP-44 키 파생.

use super::protection::{DecryptedWallet, WalletProtection, WALLET_VERSION_SEALED};
use super::EncryptedWallet;
use crate::i18n::{tf, ts};
use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::Payload;
use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use alloy::signers::local::{coins_bip39::English, MnemonicBuilder, PrivateKeySigner};
use argon2::Argon2;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use zeroize::Zeroizing;

/// wallet.enc v3의 Argon2id 설정. 메모리와 반복 횟수는 RFC 9106 §4의
/// 메모리 제약 환경 권장값을 따르며 병렬도는 1로 설정한다.
pub(super) const KDF_M_V3: u32 = 65536; // KiB = 64 MiB
pub(super) const KDF_T_V3: u32 = 3;
pub(super) const KDF_P_V3: u32 = 1;

/// v2 파일 호환용 기본 파라미터(19 MiB / t=2 / p=1). kdf 필드가 없는 기존 파일 복호화에 사용한다.
pub(super) const KDF_M_V2: u32 = 19_456;
pub(super) const KDF_T_V2: u32 = 2;
pub(super) const KDF_P_V2: u32 = 1;

/// 파일에서 읽은 KDF 파라미터 상한(과도한 메모리 할당·DoS 방지).
const KDF_M_MAX: u32 = 262_144; // KiB = 256 MiB
const KDF_T_MAX: u32 = 10;
const KDF_P_MAX: u32 = 4;

pub(super) fn default_kdf_m() -> u32 {
    KDF_M_V2
}
pub(super) fn default_kdf_t() -> u32 {
    KDF_T_V2
}
pub(super) fn default_kdf_p() -> u32 {
    KDF_P_V2
}

/// 니모닉에서 표준 BIP-44 경로(m/44'/60'/0'/0/{index})로 계정 서명자를 파생한다.
pub(crate) fn signer_for_account(phrase: &str, index: u32) -> Result<PrivateKeySigner, String> {
    MnemonicBuilder::<English>::default()
        .phrase(phrase)
        .index(index)
        .and_then(|b| b.build())
        .map_err(|e| {
            tf!(
                "복구 문구에서 키를 만들지 못했습니다: {e}",
                "Couldn't derive the key from the recovery phrase: {e}"
            )
        })
}

/// 니모닉에서 계정 0 서명자를 파생한다.
pub(super) fn signer_from_phrase(phrase: &str) -> Result<PrivateKeySigner, String> {
    signer_for_account(phrase, 0)
}

/// 니모닉에서 계정 0 EVM 주소(EIP-55 체크섬)를 파생한다.
pub(super) fn derive_address(phrase: &str) -> Result<String, String> {
    Ok(signer_from_phrase(phrase)?.address().to_string())
}

/// 비밀번호·솔트·Argon2id 파라미터로 32바이트 대칭키를 유도한다.
/// 반환값을 `Zeroizing` 으로 감싸 모든 종료 경로에서 메모리를 0으로 지운다.
pub(super) fn derive_key(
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
            "지갑 파일의 암호 설정이 비정상적으로 큽니다. 파일이 손상되었을 수 있습니다. 복구 문구로 복원하십시오.",
            "The wallet file's key-derivation settings are abnormally large. The file may be damaged — restore from your recovery phrase."
        )
        .into());
    }
    let params = Params::new(m, t, p, Some(32)).map_err(|e| {
        tf!(
            "키 유도 설정이 올바르지 않습니다: {e}",
            "Key-derivation parameters are invalid: {e}"
        )
    })?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut *key)
        .map_err(|e| tf!("키를 유도하지 못했습니다: {e}", "Couldn't derive the key: {e}"))?;
    Ok(key)
}

/// 지정한 버전·KDF 파라미터로 니모닉을 AES-256-GCM 암호화한다.
pub(super) fn encrypt_with(
    phrase: &str,
    address: &str,
    password: &str,
    version: u8,
    m: u32,
    t: u32,
    p: u32,
) -> Result<EncryptedWallet, String> {
    let protection = match version {
        WALLET_VERSION_SEALED => {
            let mut wallet_id = [0; 16];
            OsRng.fill_bytes(&mut wallet_id);
            if wallet_id == [0; 16] {
                return Err(super::protection::damaged());
            }
            WalletProtection::Sealed { wallet_id }
        }
        2 | 3 => WalletProtection::Legacy,
        _ => return Err(super::protection::damaged()),
    };
    let aad = protection.aad(address)?;
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);

    let key = derive_key(password, &salt, m, t, p)?;
    let cipher = Aes256Gcm::new_from_slice(&*key)
        .map_err(|e| tf!("암호화를 준비하지 못했습니다: {e}", "Couldn't set up encryption: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: phrase.as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|e| tf!("암호화하지 못했습니다: {e}", "Encryption failed: {e}"))?;

    let mut wallet = EncryptedWallet {
        accounts_sig: None,
        version,
        wallet_id: protection
            .id()
            .ok()
            .map(alloy::primitives::hex::encode_prefixed),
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
    };
    if version == WALLET_VERSION_SEALED {
        wallet.derive_and_sign_accounts(phrase)?;
    }
    Ok(wallet)
}

/// 니모닉을 최신 형식(v4, AAD)으로 암호화한다.
pub(super) fn encrypt_wallet(
    phrase: &str,
    address: &str,
    password: &str,
) -> Result<EncryptedWallet, String> {
    encrypt_with(
        phrase,
        address,
        password,
        WALLET_VERSION_SEALED,
        KDF_M_V3,
        KDF_T_V3,
        KDF_P_V3,
    )
}

/// 암호화된 지갑에서 니모닉을 복호화한다(`Zeroizing` 반환으로 드랍 시 메모리 0 초기화).
pub(crate) fn decrypt_wallet(
    w: &EncryptedWallet,
    password: &str,
) -> Result<Zeroizing<String>, String> {
    Ok(decrypt_protected(w, password)?.phrase)
}

pub(crate) fn decrypt_protected(
    w: &EncryptedWallet,
    password: &str,
) -> Result<DecryptedWallet, String> {
    let protection = w.protection()?;
    let aad = protection.aad(&w.address)?;
    let salt = B64
        .decode(&w.salt)
        .map_err(|e| tf!("솔트를 읽지 못했습니다: {e}", "Couldn't decode the salt: {e}"))?;
    let nonce_bytes = B64
        .decode(&w.nonce)
        .map_err(|e| tf!("논스를 읽지 못했습니다: {e}", "Couldn't decode the nonce: {e}"))?;
    let ciphertext = B64.decode(&w.ciphertext).map_err(|e| {
        tf!(
            "암호문을 읽지 못했습니다: {e}",
            "Couldn't decode the ciphertext: {e}"
        )
    })?;

    // 파일에 기록된 파라미터로 키 유도(v2 파일은 serde 기본값 사용).
    let key = derive_key(password, &salt, w.kdf_m, w.kdf_t, w.kdf_p)?;
    let cipher = Aes256Gcm::new_from_slice(&*key)
        .map_err(|e| tf!("암호화를 준비하지 못했습니다: {e}", "Couldn't set up encryption: {e}"))?;
    // `Nonce::from_slice` 는 길이가 12 가 아니면 패닉하므로 먼저 검증한다.
    if nonce_bytes.len() != 12 {
        return Err(ts!(
            "지갑 파일이 손상되었습니다(논스 길이).",
            "The wallet file is damaged (nonce length)."
        )
        .into());
    }
    let nonce = Nonce::from_slice(&nonce_bytes);
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| {
                ts!("비밀번호가 올바르지 않습니다", "That password isn't right").to_string()
            })?,
    );

    let phrase = std::str::from_utf8(&plaintext)
        .map(|s| Zeroizing::new(s.to_owned()))
        .map_err(|e| {
            tf!(
                "복호화한 데이터가 손상되었습니다: {e}",
                "The decrypted data is damaged: {e}"
            )
        })?;
    Ok(DecryptedWallet { phrase, protection })
}

/// 복구 문구의 공백·줄바꿈을 단일 공백으로 정규화하고 ASCII 소문자로 변환한다.
/// 중간 힙 사본이 제로화 없이 남지 않도록 입력 길이만큼 사전 할당한 `Zeroizing<String>` 에 직접 쌓는다.
pub(super) fn normalize_mnemonic(phrase: &str) -> Zeroizing<String> {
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
pub(super) fn build_imported_wallet(
    phrase: &str,
    password: &str,
) -> Result<EncryptedWallet, String> {
    let normalized = normalize_mnemonic(phrase);
    let count = normalized.split_whitespace().count();
    if !matches!(count, 12 | 15 | 18 | 21 | 24) {
        return Err(tf!(
            "복구 문구는 12·15·18·21·24단어 중 하나여야 합니다 (지금 {count}개)",
            "A recovery phrase has 12, 15, 18, 21, or 24 words (this one has {count})"
        ));
    }
    // BIP-39 단어·체크섬 검증 및 주소 파생(내부 파생 에러 문구는 노출하지 않는다).
    let address = derive_address(&normalized).map_err(|_| {
        ts!(
            "복구 문구가 올바르지 않습니다. 단어와 순서를 다시 확인해 주십시오.",
            "That recovery phrase isn't valid. Check the words and their order."
        )
        .to_string()
    })?;

    let mut w = encrypt_wallet(&normalized, &address, password)?;
    w.backed_up = true;
    Ok(w)
}
