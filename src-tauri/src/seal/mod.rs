// 설정 보호와 복구. 쓰기 순서는 FinancePermit → 봉인 → 지갑 → 설정 → 신뢰 주소 → 등록부.
mod anchor;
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
