// macOS 키체인 보안 저장소(데이터 보호 키체인 우선, 미서명 빌드만 로그인 키체인 폴백).

use super::{StoreTier, StoredItem};
use crate::i18n::ts;
use security_framework::os::macos::keychain::SecKeychain;
use security_framework::passwords::{
    delete_generic_password, delete_generic_password_options, generic_password,
    get_generic_password, set_generic_password_options, PasswordOptions,
};
use std::sync::OnceLock;

const SERVICE: &str = "com.dinggi5.kura";
const NOT_FOUND: i32 = -25300; // errSecItemNotFound
const MISSING_ENTITLEMENT: i32 = -34018; // errSecMissingEntitlement
const DUPLICATE_ITEM: i32 = -25299; // errSecDuplicateItem
const MAX_LEGACY_DELETE: usize = 16;

// 엔타이틀먼트 부재만 확정 신호로 캐시한다. 잠김·일시 오류로 저장소를 내려 잡지 않는다.
static DP_AVAILABLE: OnceLock<bool> = OnceLock::new();

fn failed() -> String {
    ts!(
        "기기 보안 저장소에 접근하지 못했습니다.",
        "Couldn't access the device's secure storage."
    )
    .into()
}

fn dp_possible() -> bool {
    DP_AVAILABLE.get() != Some(&false)
}

fn protected_options(account: &str) -> PasswordOptions {
    let mut opts = PasswordOptions::new_generic_password(SERVICE, account);
    opts.use_protected_keychain();
    opts.set_access_synchronized(Some(false));
    opts
}

pub(crate) fn is_protected() -> bool {
    DP_AVAILABLE.get() == Some(&true)
}

fn get_legacy(account: &str) -> Result<Option<StoredItem>, String> {
    match get_generic_password(SERVICE, account) {
        Ok(bytes) => Ok(Some(StoredItem {
            bytes,
            tier: StoreTier::Legacy,
        })),
        Err(e) if e.code() == NOT_FOUND => Ok(None),
        Err(_) => Err(failed()),
    }
}

pub(crate) fn get(account: &str) -> Result<Option<StoredItem>, String> {
    if dp_possible() {
        match generic_password(protected_options(account)) {
            Ok(bytes) => {
                let _ = DP_AVAILABLE.set(true);
                return Ok(Some(StoredItem {
                    bytes,
                    tier: StoreTier::Protected,
                }));
            }
            // 보호 사본이 없으면 이전 판이 로그인 키체인에 남긴 항목을 옮겨 오도록 읽는다.
            Err(e) if e.code() == NOT_FOUND => {
                let _ = DP_AVAILABLE.set(true);
            }
            Err(e) if e.code() == MISSING_ENTITLEMENT => {
                let _ = DP_AVAILABLE.set(false);
            }
            Err(_) => return Err(failed()),
        }
    }
    get_legacy(account)
}

/// 보호 저장에 성공하면 `Some(())`, 엔타이틀먼트가 없어 로그인 키체인으로 내려가야 하면 `None`.
fn set_protected(account: &str, bytes: &[u8]) -> Result<Option<()>, String> {
    if !dp_possible() {
        return Ok(None);
    }
    match set_generic_password_options(bytes, protected_options(account)) {
        Ok(()) => {
            let _ = DP_AVAILABLE.set(true);
            // 로그인 키체인에 남은 이전 사본은 다른 프로세스가 바꿀 수 있어 정리한다.
            let _ = delete_legacy(account);
            Ok(Some(()))
        }
        Err(e) if e.code() == MISSING_ENTITLEMENT => {
            let _ = DP_AVAILABLE.set(false);
            Ok(None)
        }
        Err(_) => Err(failed()),
    }
}

/// 파일 기반 키체인에서 같은 이름의 중복 항목이 남아도 모두 지운다.
fn delete_legacy(account: &str) -> Result<(), String> {
    for _ in 0..MAX_LEGACY_DELETE {
        match delete_generic_password(SERVICE, account) {
            Ok(()) => continue,
            Err(e) if e.code() == NOT_FOUND => return Ok(()),
            Err(_) => return Err(failed()),
        }
    }
    Err(failed())
}

/// 기존 항목을 고치지 않고 지운 뒤 새로 만들어 로그인 키체인에서 선점된 접근 목록을 물려받지 않는다.
pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
    if set_protected(account, bytes)?.is_some() {
        return Ok(());
    }
    let keychain = SecKeychain::default().map_err(|_| failed())?;
    for _ in 0..2 {
        delete_legacy(account)?;
        match keychain.add_generic_password(SERVICE, account, bytes) {
            Ok(()) => return Ok(()),
            // 지운 직후 다른 프로세스가 다시 만들었으면 한 번만 더 지우고 시도한다.
            Err(e) if e.code() == DUPLICATE_ITEM => continue,
            Err(_) => return Err(failed()),
        }
    }
    Err(failed())
}

pub(crate) fn delete(account: &str) -> Result<(), String> {
    if dp_possible() {
        match delete_generic_password_options(protected_options(account)) {
            Ok(()) => {
                let _ = DP_AVAILABLE.set(true);
            }
            Err(e) if e.code() == NOT_FOUND => {
                let _ = DP_AVAILABLE.set(true);
            }
            Err(e) if e.code() == MISSING_ENTITLEMENT => {
                let _ = DP_AVAILABLE.set(false);
            }
            Err(_) => return Err(failed()),
        }
    }
    // get()이 보호 키체인 NOT_FOUND 시 로그인 키체인으로 폴백하므로 레거시 삭제 오류도 전파한다.
    delete_legacy(account)
}
