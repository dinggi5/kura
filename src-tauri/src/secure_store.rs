// 앱 전용 OS 보안 저장소(macOS 키체인 일반 암호 항목). 디스크 사본과 따로 두어야 하는 작은 기준값만 둔다.
#[cfg(any(test, not(target_os = "macos")))]
#[allow(unused_imports)]
pub(crate) use fake::{delete, get, set};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use fake::set_failing;
#[cfg(all(not(test), target_os = "macos"))]
#[allow(unused_imports)]
pub(crate) use keychain::{delete, get, set};

#[cfg(all(not(test), target_os = "macos"))]
mod keychain {
    use crate::i18n::ts;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    const SERVICE: &str = "com.dinggi5.kura";
    const NOT_FOUND: i32 = -25300; // errSecItemNotFound

    fn failed() -> String {
        ts!(
            "기기 보안 저장소에 접근하지 못했습니다.",
            "Couldn't access the device's secure storage."
        )
        .into()
    }

    pub(crate) fn get(account: &str) -> Result<Option<Vec<u8>>, String> {
        match get_generic_password(SERVICE, account) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(_) => Err(failed()),
        }
    }

    pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
        set_generic_password(SERVICE, account, bytes).map_err(|_| failed())
    }

    #[allow(dead_code)]
    pub(crate) fn delete(account: &str) -> Result<(), String> {
        match delete_generic_password(SERVICE, account) {
            Err(e) if e.code() != NOT_FOUND => Err(failed()),
            _ => Ok(()),
        }
    }
}

// 테스트는 임시 폴더별로 항목을 나눠 같은 스레드 안의 여러 지갑 시나리오가 서로 섞이지 않게 한다.
#[cfg(any(test, not(target_os = "macos")))]
mod fake {
    use std::{
        collections::HashMap,
        sync::{LazyLock, Mutex},
    };

    #[cfg(test)]
    thread_local!(static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    /// 현재 스레드의 테스트 보안 저장소가 모든 요청에 실패하게 한다.
    #[cfg(test)]
    pub(crate) fn set_failing(on: bool) {
        FAIL.set(on);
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
    #[derive(Hash, PartialEq, Eq)]
    enum Scope {
        Dir(std::path::PathBuf),
        Thread(std::thread::ThreadId),
    }

    #[cfg(not(test))]
    type Scope = ();

    type Key = (Scope, String);
    static ITEMS: LazyLock<Mutex<HashMap<Key, Vec<u8>>>> = LazyLock::new(Default::default);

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

    fn items() -> std::sync::MutexGuard<'static, HashMap<Key, Vec<u8>>> {
        ITEMS.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn get(account: &str) -> Result<Option<Vec<u8>>, String> {
        check_fail()?;
        Ok(items().get(&key(account)).cloned())
    }

    pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
        check_fail()?;
        items().insert(key(account), bytes.to_vec());
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn delete(account: &str) -> Result<(), String> {
        check_fail()?;
        items().remove(&key(account));
        Ok(())
    }
}
