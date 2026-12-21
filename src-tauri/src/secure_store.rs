// 앱 전용 OS 보안 저장소(macOS 키체인 일반 암호 항목). 디스크 사본과 따로 두어야 하는 작은 기준값만 둔다.
#[cfg(any(test, not(target_os = "macos")))]
#[allow(unused_imports)]
pub(crate) use fake::{delete, get, set};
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

    // 기준값을 지워야 하는 흐름(초기화·테스트)에서 쓴다.
    #[allow(dead_code)]
    pub(crate) fn delete(account: &str) -> Result<(), String> {
        match delete_generic_password(SERVICE, account) {
            Err(e) if e.code() != NOT_FOUND => Err(failed()),
            _ => Ok(()),
        }
    }
}

// 테스트는 스레드마다 다른 임시 폴더를 쓰므로 항목도 스레드별로 나눈다.
#[cfg(any(test, not(target_os = "macos")))]
mod fake {
    use std::{
        collections::HashMap,
        sync::{LazyLock, Mutex},
        thread::ThreadId,
    };

    type Key = (Option<ThreadId>, String);
    static ITEMS: LazyLock<Mutex<HashMap<Key, Vec<u8>>>> = LazyLock::new(Default::default);

    fn key(account: &str) -> Key {
        let scope = cfg!(test).then(|| std::thread::current().id());
        (scope, account.into())
    }

    fn items() -> std::sync::MutexGuard<'static, HashMap<Key, Vec<u8>>> {
        ITEMS.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn get(account: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(items().get(&key(account)).cloned())
    }

    pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
        items().insert(key(account), bytes.to_vec());
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn delete(account: &str) -> Result<(), String> {
        items().remove(&key(account));
        Ok(())
    }
}
