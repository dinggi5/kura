// 설정 보호와 복구. 쓰기 순서는 FinancePermit → 봉인 → 지갑 → 설정 → 신뢰 주소 → 등록부.
pub(crate) mod anchor;
mod anchor_codec;
#[cfg(test)]
mod anchor_tests;
pub(crate) mod change;
pub(crate) mod commands;
mod crypto;
pub(crate) mod diff;
pub(crate) mod gate;
mod model;
mod recovery;
mod registry;
mod snapshot;
mod storage;
#[cfg(test)]
mod tests;

use crate::i18n::ts;
use crate::policy::{BASE_MAINNET_ID, BASE_SEPOLIA_ID};

const CHAINS: [u64; 2] = [BASE_MAINNET_ID, BASE_SEPOLIA_ID];
pub(crate) const STALE: &str = "SEAL_STALE";
pub(crate) const NEEDS_UNLOCK: &str = "SEAL_NEEDS_UNLOCK";

fn invalid() -> String {
    ts!(
        "설정 보호 기록을 확인할 수 없습니다.",
        "Couldn't verify the settings protection record."
    )
    .into()
}

pub(crate) use recovery::{bootstrap, upgrade_legacy};
pub(crate) use registry::Registry;
pub(crate) use storage::durable;

pub(crate) fn write_guard() -> std::sync::MutexGuard<'static, ()> {
    storage::guard()
}

/// 테스트에서 프로세스 재시작을 흉내 낸다: 메모리 순번 감시와 키체인 캐시를 비운다.
#[cfg(test)]
pub(crate) fn restart_for_test() {
    storage::forget_runtime();
    anchor::forget_cache();
}

/// 테스트에서 보안 저장소 상태가 바뀔 때 현재 폴더의 봉인 기준 캐시만 비운다.
#[cfg(test)]
pub(crate) fn anchor_forget_cache_for_test() {
    anchor::forget_cache();
}

/// 테스트 폴더 정리 시 해당 폴더의 봉인 순번 감시와 기준 캐시를 함께 비운다.
#[cfg(test)]
pub(crate) fn forget_test_dir(dir: &std::path::Path) {
    storage::forget_runtime_dir(dir);
    anchor::forget_dir(dir);
}
