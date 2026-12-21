// 판매자(정규화 origin)별 빈도 한도. AI가 같은 데이터를 되풀이 사는 고리를 승인 창 전에 끊는다.
// 돈의 상한은 GUI의 한도·예산이 따로 건다. 여기서는 내역을 못 읽으면 막는 쪽을 택한다.

use crate::{tf, ts};
use kura_shared::{
    account_file_name, chain_file_name, history_owned_by, normalize_origin_parts,
    seller_rate_exceeded, HistoryEntry, SELLER_PER_MIN,
};
use reqwest::Url;
use std::path::Path;

fn unreadable() -> String {
    ts!(
        "결제 내역을 확인하지 못해 이 판매자에게 얼마나 자주 결제했는지 셀 수 없습니다. 아무것도 결제하지 않았습니다.",
        "Couldn't read the payment history to check how often this seller was paid. Nothing was paid."
    )
    .into()
}

fn exceeded() -> String {
    tf!(
        "이 판매자에게 1분 안에 이미 {}번 결제했습니다. 같은 데이터를 반복해서 사고 있지 않은지 확인하고 잠시 뒤 다시 시도하십시오. 아무것도 결제하지 않았습니다.",
        "Already {} payments to this seller within a minute. Check you aren't buying the same data in a loop, then try again shortly. Nothing was paid.",
        SELLER_PER_MIN
    )
}

/// 결제 대상 URL의 정규화 origin(GUI 내역의 `origin`과 같은 규칙).
pub(super) fn seller_origin(url: &Url) -> Option<String> {
    let userinfo = !url.username().is_empty() || url.password().is_some();
    normalize_origin_parts(url.scheme(), url.host_str()?, url.port(), userinfo).ok()
}

/// `dir`의 체인·계정 내역으로 한도를 검사한다. 내역 파일이 없으면 결제 기록이 없는 것이다.
pub fn seller_check_in(
    dir: &Path,
    chain_id: u64,
    account: u32,
    from: &str,
    url: &Url,
    now: u64,
) -> Result<(), String> {
    let origin = seller_origin(url).ok_or_else(unreadable)?;
    let path = dir.join(account_file_name(
        &chain_file_name(chain_id, "history"),
        account,
    ));
    // 최근 기록은 본 파일에 남으므로 1분 창을 세는 데 보관 파일은 필요 없다.
    let entries: Vec<HistoryEntry> = match std::fs::read(&path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|_| unreadable())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(unreadable()),
    };
    let mine: Vec<HistoryEntry> = entries
        .into_iter()
        .filter(|e| history_owned_by(e, from))
        .collect();
    if seller_rate_exceeded(&mine, &origin, now) {
        return Err(exceeded());
    }
    Ok(())
}

/// 요청에 각인될 체인과 지금 활성 계정 기준으로 검사한다.
pub fn seller_check(chain_id: u64, url: &Url) -> Result<(), String> {
    let dir = crate::wallet::jigap_dir().map_err(|_| unreadable())?;
    let status = crate::wallet::wallet_status().map_err(|_| unreadable())?;
    let from = status
        .accounts
        .iter()
        .find(|a| a.index == status.account)
        .map(|a| a.address.clone())
        .or(status.address)
        .ok_or_else(unreadable)?;
    seller_check_in(
        &dir,
        chain_id,
        status.account,
        &from,
        url,
        crate::payment::now_secs(),
    )
}
