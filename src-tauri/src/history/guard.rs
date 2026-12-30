// 연타와 금액 변경을 같은 소유자·시간 창에서 한 번에 판정한다.
use super::corpus::{is_payment, window, GuardScope};
use super::HistoryEntry;
use crate::policy::{self, KIND_TRANSFER, KIND_X402, RAPID_MAX};
use alloy::primitives::{hex, keccak256, U256};

pub(crate) fn normalize_resource_url(raw: &str) -> Result<(String, String), String> {
    let url = tauri::Url::parse(raw).map_err(|_| "INVALID_RESOURCE")?;
    // URL 파서가 빈 사용자 정보('https://@host')를 지워도 거부한다.
    let authority = raw
        .trim()
        .split_once(':')
        .ok_or("INVALID_RESOURCE")?
        .1
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    let origin = policy::normalize_origin_parts(
        url.scheme(),
        url.host_str().ok_or("INVALID_RESOURCE")?,
        url.port(),
        authority.contains('@') || !url.username().is_empty() || url.password().is_some(),
    )?;
    let target = policy::normalize_target_parts(&origin, url.path());
    Ok((
        origin,
        hex::encode(keccak256(format!("kura-target-v1\0{target}"))),
    ))
}

pub(crate) fn is_normalized_origin(raw: &str) -> bool {
    normalize_resource_url(raw).is_ok_and(|(origin, _)| origin == raw)
}

pub(super) fn in_window(ts: u64, now: u64, window: u64) -> bool {
    now.checked_sub(ts).is_some_and(|age| age <= window)
}

pub(super) fn units(token: &str, amount: &str) -> Option<U256> {
    match token {
        "USDC" => crate::limits::parse_usdc_nonneg(amount, 6).ok(),
        "ETH" => crate::limits::parse_eth_nonneg(amount).ok(),
        _ => None,
    }
}

pub(crate) struct RequestInfo<'a> {
    pub kind: &'a str,
    pub token: &'a str,
    pub to: &'a str,
    pub amount: &'a str,
    pub target: Option<&'a (String, String)>,
}

#[derive(Default, Debug)]
pub(crate) struct Burst {
    pub repeat: Option<u64>,
    pub other_amount: Option<(u64, String)>,
    pub count: usize,
    pub evidence: Vec<String>,
    pub unreadable: bool,
}

pub(crate) fn check_burst_and_amount(
    scope: &GuardScope,
    req: &RequestInfo<'_>,
    now: u64,
) -> Result<Burst, ()> {
    let rows = window(scope, now)?;
    evaluate(&rows, req, now)
}

/// rows는 활성 상태이면서 시간 창에 속하는 최신순 거래다.
fn evaluate(rows: &[HistoryEntry], req: &RequestInfo<'_>, now: u64) -> Result<Burst, ()> {
    let mut burst = Burst::default();
    let mut rapid_ids = Vec::new();
    let to = policy::normalize_evm_address(req.to).map_err(|_| ())?;
    let want = units(req.token, req.amount).ok_or(())?;
    for e in rows
        .iter()
        .filter(|e| e.vault_action.is_empty() && e.token == req.token)
    {
        let recipient = e.to.trim().eq_ignore_ascii_case(&to);
        let origin = is_payment(e) && req.target.is_some_and(|(origin, _)| *origin == e.origin);
        let same_target = match req.kind {
            KIND_X402 => {
                is_payment(e) && req.target.is_some_and(|(_, hash)| *hash == e.target_hash)
            }
            KIND_TRANSFER => !is_payment(e) && recipient,
            _ => return Err(()),
        };
        if recipient || origin {
            rapid_ids.push(format!("rapid:{}", e.id));
        }
        let Some(amount) = units(req.token, &e.amount) else {
            burst.unreadable = true;
            continue;
        };
        if recipient && amount == want && burst.repeat.is_none() {
            burst.repeat = Some(now - e.ts);
            burst.evidence.push(format!("repeat:{}", e.id));
        }
        if same_target && amount != want && burst.other_amount.is_none() {
            burst.other_amount = Some((now - e.ts, e.amount.clone()));
            burst.evidence.push(format!("amount:{}", e.id));
        }
    }
    burst.count = rapid_ids.len();
    if burst.count >= RAPID_MAX {
        burst.evidence.extend(rapid_ids);
    }
    burst.evidence.sort_unstable();
    Ok(burst)
}
