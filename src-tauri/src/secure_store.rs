// 앱 전용 OS 보안 저장소(macOS 키체인 일반 암호 항목). 디스크 사본과 따로 두어야 하는 작은 기준값만 둔다.
// 서명된 배포본은 데이터 보호 키체인에 두어 같은 사용자의 다른 프로세스가 지우거나 바꾸지 못하게 하고,
// 엔타이틀먼트가 없는 빌드만 로그인 키체인으로 내려간다.
#[cfg(any(test, not(target_os = "macos")))]
#[allow(unused_imports)]
pub(crate) use fake::{delete, get, is_protected, set};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use fake::{
    clear_dir, delete_legacy, get_legacy_raw, get_protected_raw, plant_legacy, set_failing,
    set_failing_keep_cache, set_protected_mode,
};
#[cfg(all(not(test), target_os = "macos"))]
#[allow(unused_imports)]
pub(crate) use keychain::{delete, get, is_protected, set};

/// 항목을 읽어 온 저장소.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreTier {
    /// 데이터 보호 키체인(앱 서명 그룹 전용).
    Protected,
    /// 로그인 키체인(같은 사용자의 다른 프로세스가 접근할 수 있다).
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredItem {
    pub(crate) bytes: Vec<u8>,
    pub(crate) tier: StoreTier,
}

#[cfg(all(not(test), target_os = "macos"))]
mod keychain {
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
}

// 테스트는 임시 폴더별로 항목을 나눠 같은 스레드 안의 여러 지갑 시나리오가 서로 섞이지 않게 한다.
#[cfg(any(test, not(target_os = "macos")))]
mod fake {
    use super::{StoreTier, StoredItem};
    use std::{
        collections::HashMap,
        sync::{LazyLock, Mutex},
    };

    #[cfg(test)]
    thread_local!(static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    #[cfg(test)]
    thread_local!(static PROTECTED_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    /// 현재 스레드의 테스트 보안 저장소가 모든 요청에 실패하게 한다.
    #[cfg(test)]
    pub(crate) fn set_failing(on: bool) {
        FAIL.set(on);
        crate::integrity::clear_cache();
        crate::checkpoint_key::clear_cache();
        crate::seal::anchor_forget_cache_for_test();
    }

    /// 테스트에서 실패 백오프 캐시를 유지한 채 저장소 오류만 켠다/끈다.
    #[cfg(test)]
    pub(crate) fn set_failing_keep_cache(on: bool) {
        FAIL.set(on);
    }

    /// 현재 스레드를 데이터 보호 키체인이 있는 배포본처럼 동작하게 한다.
    #[cfg(test)]
    pub(crate) fn set_protected_mode(on: bool) {
        PROTECTED_MODE.set(on);
    }

    #[cfg(test)]
    fn check_fail() -> Result<(), String> {
        if FAIL.get() {
            return Err("주입된 보안 저장소 오류".into());
        }
        Ok(())
    }

    #[cfg(not(test))]
    fn check_fail() -> Result<(), String> {
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn is_protected() -> bool {
        PROTECTED_MODE.get()
    }

    #[cfg(not(test))]
    pub(crate) fn is_protected() -> bool {
        false
    }

    #[cfg(test)]
    #[derive(Hash, PartialEq, Eq)]
    enum Scope {
        Dir(std::path::PathBuf),
        Thread(std::thread::ThreadId),
    }

    #[cfg(not(test))]
    type Scope = ();

    type Key = (Scope, String);

    #[derive(Default)]
    struct Items {
        protected: HashMap<Key, Vec<u8>>,
        legacy: HashMap<Key, Vec<u8>>,
    }

    static ITEMS: LazyLock<Mutex<Items>> = LazyLock::new(Default::default);

    #[cfg(test)]
    fn scope() -> Scope {
        crate::store::test_dir::get()
            .map_or_else(|| Scope::Thread(std::thread::current().id()), Scope::Dir)
    }

    #[cfg(not(test))]
    fn scope() -> Scope {}

    fn key(account: &str) -> Key {
        (scope(), account.into())
    }

    fn items() -> std::sync::MutexGuard<'static, Items> {
        ITEMS.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn get(account: &str) -> Result<Option<StoredItem>, String> {
        check_fail()?;
        let all = items();
        let k = key(account);
        if is_protected() {
            if let Some(bytes) = all.protected.get(&k) {
                return Ok(Some(StoredItem {
                    bytes: bytes.clone(),
                    tier: StoreTier::Protected,
                }));
            }
        }
        Ok(all.legacy.get(&k).map(|bytes| StoredItem {
            bytes: bytes.clone(),
            tier: StoreTier::Legacy,
        }))
    }

    pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
        check_fail()?;
        let mut all = items();
        let k = key(account);
        if is_protected() {
            all.legacy.remove(&k);
            all.protected.insert(k, bytes.to_vec());
        } else {
            all.legacy.insert(k, bytes.to_vec());
        }
        Ok(())
    }

    pub(crate) fn delete(account: &str) -> Result<(), String> {
        check_fail()?;
        let mut all = items();
        let k = key(account);
        all.protected.remove(&k);
        all.legacy.remove(&k);
        Ok(())
    }

    /// 다른 프로세스가 로그인 키체인 항목을 덮어쓰거나 먼저 만든 상황.
    #[cfg(test)]
    pub(crate) fn plant_legacy(account: &str, bytes: &[u8]) {
        items().legacy.insert(key(account), bytes.to_vec());
    }

    /// 다른 프로세스가 로그인 키체인 항목을 지운 상황.
    #[cfg(test)]
    pub(crate) fn delete_legacy(account: &str) {
        items().legacy.remove(&key(account));
    }

    #[cfg(test)]
    pub(crate) fn get_protected_raw(account: &str) -> Option<Vec<u8>> {
        items().protected.get(&key(account)).cloned()
    }

    #[cfg(test)]
    pub(crate) fn get_legacy_raw(account: &str) -> Option<Vec<u8>> {
        items().legacy.get(&key(account)).cloned()
    }

    /// 테스트 폴더 정리 시 해당 폴더에 묶인 가상 키체인 항목만 제거한다.
    #[cfg(test)]
    pub(crate) fn clear_dir(dir: &std::path::Path) {
        let mut all = items();
        all.protected
            .retain(|(s, _), _| !matches!(s, Scope::Dir(p) if p == dir));
        all.legacy
            .retain(|(s, _), _| !matches!(s, Scope::Dir(p) if p == dir));
    }
}
