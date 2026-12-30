// 앱 전용 OS 보안 저장소(macOS 키체인 · Windows Credential Manager).
// 디스크 사본과 따로 두어야 하는 작은 기준값(AnchorV2 · K_cp · HEAD_V2)만 둔다.
// macOS 서명 배포본은 데이터 보호 키체인(StoreTier::Protected)을 사용하고,
// 엔타이틀먼트가 없는 macOS 빌드와 Windows Credential Manager는 동일 사용자 권한 접근 모델(StoreTier::Legacy)로 구분한다.

#[cfg(test)]
mod fake;
#[cfg(all(not(test), target_os = "macos"))]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(all(test, target_os = "windows"))]
mod windows_tests;

#[cfg(not(any(test, target_os = "macos", target_os = "windows")))]
compile_error!("secure_store requires macOS Keychain or Windows Credential Manager");

#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use fake::{
    clear_dir, delete, delete_legacy, get, get_legacy_raw, get_protected_raw, is_protected,
    plant_legacy, set, set_failing, set_failing_keep_cache, set_protected_mode,
};
#[cfg(all(not(test), target_os = "macos"))]
#[allow(unused_imports)]
pub(crate) use macos::{delete, get, is_protected, set};
#[cfg(all(not(test), target_os = "windows"))]
#[allow(unused_imports)]
pub(crate) use windows::{delete, get, is_protected, set};

/// 항목을 읽어 온 보안 저장소 계층.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreTier {
    /// macOS 데이터 보호 키체인(앱 서명 그룹 전용).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Protected,
    /// 동일 사용자 권한의 다른 프로세스도 접근할 수 있는 저장소(macOS 로그인 키체인 · Windows Credential Manager).
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredItem {
    pub(crate) bytes: Vec<u8>,
    pub(crate) tier: StoreTier,
}
