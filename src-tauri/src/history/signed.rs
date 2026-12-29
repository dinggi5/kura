// x402 서명 기록 — 정규화된 대상과 등록 에이전트·프로젝트·위임장 표지를 함께 남긴다.

use super::{guard, log_entry_with};
use crate::limits::ledger::Reservation;

/// 서명 기록에 붙이는 에이전트 표지(등록 에이전트 요청에서만 채운다).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentTag {
    pub(crate) agent: String,
    pub(crate) project: String,
    /// 이 결제를 덮은 위임장 판 id.
    pub(crate) mandate: String,
}

impl AgentTag {
    /// 위임장과 무관한 차단(전역 한도·서명 실패·판매자 빈도 등)에 쓰도록 `mandate` 표지만 비운 사본을 만든다.
    pub(crate) fn without_mandate(&self) -> Self {
        Self {
            agent: self.agent.clone(),
            project: self.project.clone(),
            mandate: String::new(),
        }
    }
}

/// 차단("blocked") 내역을 등록 에이전트 표지와 정규화 대상(origin·해시)과 함께 기록한다.
pub(crate) fn log_blocked_tagged(
    token: &str,
    to: &str,
    amount: &str,
    detail: &str,
    target: Option<(&str, &str)>,
    tag: Option<&AgentTag>,
) {
    let from = crate::wallet::active_account()
        .map(|a| a.address)
        .unwrap_or_default();
    let tag = tag.filter(|t| !t.agent.is_empty());
    let _ = log_entry_with(&from, token, to, amount, ("blocked", detail), None, target, tag);
}

/// x402 서명("signed")을 예약 일자와 함께 디스크까지 동기화해 기록한다.
/// 기록에 실패(`Err`)하면 호출자는 서명을 외부로 내보내지 않는다.
#[cfg(test)]
pub(crate) fn log_signed(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    nonce: &str,
    reservation: &Reservation,
) -> Result<String, Option<String>> {
    log_signed_with_target(from, token, to, amount, nonce, reservation, None)
}

/// 원문 URL 대신 정규화된 origin과 경로 해시만 서명 이력에 남긴다.
#[cfg(test)]
pub(crate) fn log_signed_with_target(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    nonce: &str,
    reservation: &Reservation,
    target: Option<(&str, &str)>,
) -> Result<String, Option<String>> {
    log_signed_tagged(from, token, to, amount, nonce, reservation, target, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn log_signed_tagged(
    from: &str,
    token: &str,
    to: &str,
    amount: &str,
    nonce: &str,
    reservation: &Reservation,
    target: Option<(&str, &str)>,
    tag: Option<&AgentTag>,
) -> Result<String, Option<String>> {
    if let Some((origin, hash)) = target {
        if !guard::is_normalized_origin(origin)
            || hash.len() != 64
            || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(None);
        }
    }
    let tag = tag.filter(|t| !t.agent.is_empty());
    let id = log_entry_with(
        from,
        token,
        to,
        amount,
        ("signed", nonce),
        Some(reservation),
        target,
        tag,
    )?;
    // 고정 목록을 쓰지 못해도 내역이 같은 근거를 갖고 있어 서명은 막지 않는다.
    if let Some((origin, _)) = target {
        if super::pins::remember(reservation.chain_id, &reservation.owner, origin, to, &id).is_err()
        {
            eprintln!("[pins] 수취 주소를 고정하지 못했습니다");
        }
    }
    Ok(id)
}
