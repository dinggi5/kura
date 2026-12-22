// 한도 예약과 판매자 고정의 두 번째 증거 — 장부·목록이 기준점과 어긋나면 내역에서 다시 세운다.
use super::archive::{read_archive_checked, read_history_checked, HistoryRead};
use super::{corpus, guard, history_guard, HistoryEntry};
use crate::policy::{self, WalletOwner};
use crate::{store, wallet};
use std::collections::BTreeMap;

/// 현재 지갑 모든 계정의 내역(본 파일 + 보관 파일 전체)에서 `day` 에 `owner` 한도로 예약된 항목을 모은다.
/// 한 계정이라도 읽지 못하면 일부만 센 누계를 내놓지 않는다.
pub(crate) fn reserved_on(
    chain_id: u64,
    owner: &WalletOwner,
    day: u64,
) -> Result<Vec<HistoryEntry>, ()> {
    let mut rows = reserved_by(chain_id, owner)?;
    rows.retain(|e| e.reserved_day == day);
    Ok(rows)
}

/// `owner` 한도로 예약된 모든 항목(날짜 무관).
pub(crate) fn reserved_by(chain_id: u64, owner: &WalletOwner) -> Result<Vec<HistoryEntry>, ()> {
    let wallet = wallet::read_encrypted().map_err(|_| ())?;
    if wallet::identity::root_owner_from_encrypted(&wallet).map_err(|_| ())? != *owner {
        return Err(());
    }
    let dir = store::jigap_dir().map_err(|_| ())?;
    let base = policy::chain_file_name(chain_id, "history");
    let mut rows = Vec::new();
    let _g = history_guard();
    for account in wallet.accounts() {
        let hot = dir.join(policy::account_file_name(&base, account.index));
        match read_history_checked(&hot) {
            HistoryRead::Loaded(list) => rows.extend(list),
            HistoryRead::Missing => {}
            HistoryRead::Unreadable => return Err(()),
        }
        let archive = policy::history_archive_path(&hot);
        rows.extend(read_archive_checked(&archive).map_err(|_| ())?);
    }
    let owner = owner.as_str();
    rows.retain(|e| {
        !e.id.is_empty()
            && e.spend_owner
                .as_deref()
                .and_then(|raw| WalletOwner::parse(raw).ok())
                .is_some_and(|o| o.as_str() == owner)
    });
    Ok(rows)
}

/// 고정 목록이 끊겼을 때 남아 있는 내역에서 `owner` 의 x402 출처별 수취 주소를 최대한 복원한다.
pub(crate) fn signed_pins(
    chain_id: u64,
    owner: &WalletOwner,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let Ok(rows) = reserved_by(chain_id, owner) else {
        return BTreeMap::new();
    };
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for e in rows {
        if !corpus::is_payment(&e) || !guard::is_normalized_origin(&e.origin) {
            continue;
        }
        let Ok(to) = policy::normalize_evm_address(&e.to) else {
            continue;
        };
        out.entry(e.origin)
            .or_default()
            .entry(to)
            .or_insert(e.id);
    }
    out
}
