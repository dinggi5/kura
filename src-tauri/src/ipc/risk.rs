// 대기 요청의 위험을 합산한다. 파일 슬롯은 조회 전후 요청을 읽을 때만 보유한다.
use super::{review, PaymentRequest};
use crate::finance::FINANCE_GATE;
use crate::history::corpus::{GuardScope, OwnerHistory};
use crate::history::guard::{
    check_burst_and_amount, is_normalized_origin, normalize_resource_url, RequestInfo,
};
use crate::policy::{self, TaintReason, TaintStoreFile, KIND_X402};
use crate::similar::{self, SimilarMatch};
use crate::store::{data_dir, now_secs};
use alloy::primitives::{hex, keccak256};
use serde::Serialize;
use std::io::Read;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnverifiedField {
    Resource,
    History,
    Trusted,
    Corpus,
    Owner,
    Taint,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Risk {
    Repeat {
        secs: u64,
    },
    AmountChanged {
        secs: u64,
        amount: String,
    },
    Rapid {
        count: usize,
        mins: u64,
    },
    PayToChanged {
        host: String,
        known: Vec<String>,
        more: usize,
    },
    SimilarAddress {
        matches: Vec<SimilarMatch>,
    },
    Tainted {
        source: String,
        reason: TaintReason,
    },
    Unverified {
        what: UnverifiedField,
    },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct RiskReport {
    pub review_id: String,
    pub request_digest: String,
    pub risks: Vec<Risk>,
}

#[cfg(test)]
pub(crate) fn holds_autopay(report: &RiskReport) -> bool {
    holds_autopay_for(report, false)
}

/// 허용 판매자의 소액 연속 결제(`Rapid`)만 자율 승인에서 풀어 준다. 다른 위험은 하나라도 있으면 사람에게 넘긴다.
pub(crate) fn holds_autopay_for(report: &RiskReport, allow_rapid: bool) -> bool {
    report
        .risks
        .iter()
        .any(|r| !(allow_rapid && matches!(r, Risk::Rapid { .. })))
}

fn unverified(risks: &mut Vec<Risk>, what: UnverifiedField) {
    let risk = Risk::Unverified { what };
    if !risks.contains(&risk) {
        risks.push(risk);
    }
}

fn add_taint(risks: &mut Vec<Risk>, source: String, reason: TaintReason) {
    let risk = Risk::Tainted { source, reason };
    if !risks.contains(&risk) {
        risks.push(risk);
    }
}

// 읽기는 공유 잠금을 즉시 얻을 때만 진행한다. 최초 실행 시 잠금 파일을 새로 만들지 않는다.
fn read_store(key: &str, now: u64) -> Result<TaintStoreFile, ()> {
    let (path, lock) = policy::taint_store_paths(&data_dir().map_err(|_| ())?, key).ok_or(())?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let guard = match options.open(lock) {
        Ok(file) if file.metadata().map_err(|_| ())?.is_file() => file,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && !path.try_exists().map_err(|_| ())? =>
        {
            return Ok(TaintStoreFile::default())
        }
        _ => return Err(()),
    };
    guard.try_lock_shared().map_err(|_| ())?;
    let file = options.open(path).map_err(|_| ())?;
    if !file.metadata().map_err(|_| ())?.is_file() {
        return Err(());
    }
    let mut bytes = Vec::new();
    file.take(policy::TAINT_MAX_SCAN_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() > policy::TAINT_MAX_SCAN_BYTES {
        return Err(());
    }
    let mut store: TaintStoreFile = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if store.v != policy::TAINT_STORE_VERSION {
        return Err(());
    }
    policy::prune_taint_store(&mut store, now);
    Ok(store)
}

fn taint_risks(
    risks: &mut Vec<Risk>,
    req: &PaymentRequest,
    scope: &GuardScope,
    origin: Option<&str>,
    now: u64,
) {
    if !req.taint.taint_checked {
        unverified(risks, UnverifiedField::Taint);
    }
    match req
        .taint
        .tainted_from
        .as_deref()
        .and_then(|s| policy::parse_tainted_from(s).ok())
    {
        Some(Some((source, reason)))
            if reason == TaintReason::Store || is_normalized_origin(&source) =>
        {
            add_taint(risks, source, reason)
        }
        Some(None) => (),
        _ => unverified(risks, UnverifiedField::Taint),
    }

    let key = hex::encode(keccak256(scope.root_owner.as_str()));
    let mut entries = Vec::new();
    let mut degraded = false;
    for key in [key.as_str(), policy::TAINT_UNATTRIBUTED_KEY] {
        match read_store(key, now) {
            Ok(store) => {
                degraded |= store.store_degraded_at.is_some();
                entries.extend(store.entries);
            }
            Err(()) => unverified(risks, UnverifiedField::Taint),
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.at_secs));
    let valid = |s: &str| s.len() <= policy::TAINT_MAX_STR_CHARS && is_normalized_origin(s);
    for e in entries {
        if !valid(&e.source_origin)
            || e.cross_origins.len() > policy::TAINT_MAX_ITEMS_PER_ENTRY
            || e.addresses.len() > policy::TAINT_MAX_ITEMS_PER_ENTRY
            || e.cross_origins.iter().any(|o| !valid(o))
            || e.addresses.iter().any(|a| !policy::is_valid_evm_address(a))
        {
            unverified(risks, UnverifiedField::Taint);
            continue;
        }
        if origin == Some(e.source_origin.as_str()) {
            continue;
        }
        let linked = origin.is_some_and(|o| e.cross_origins.iter().any(|s| s == o));
        let addressed = e
            .addresses
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(req.to.trim()));
        let reason = if e.from_redirect && linked {
            TaintReason::Redirect
        } else if linked || addressed {
            TaintReason::Body
        } else if e.partial {
            TaintReason::Partial
        } else {
            continue;
        };
        add_taint(risks, e.source_origin, reason);
    }
    if degraded {
        add_taint(risks, String::new(), TaintReason::Store);
    }
}

fn matches_scope(req: &PaymentRequest, scope: &GuardScope) -> bool {
    (req.chain_id == 0 || req.chain_id == scope.chain_id)
        && req.account == scope.account
        && (if req.from.is_empty() {
            scope.account == 0
        } else {
            req.from.eq_ignore_ascii_case(scope.sender.as_str())
        })
}

#[cfg(test)]
pub(crate) fn assess(req: &PaymentRequest, scope: &GuardScope, now: u64) -> RiskReport {
    assess_with_policy_epoch(req, scope, now, 0)
}

pub(crate) fn assess_with_policy_epoch(
    req: &PaymentRequest,
    scope: &GuardScope,
    now: u64,
    policy_epoch: u64,
) -> RiskReport {
    use UnverifiedField::*;
    let epoch = FINANCE_GATE.wallet_epoch();
    let mut risks = Vec::new();
    let mut evidence = Vec::new();
    if !matches_scope(req, scope) {
        unverified(&mut risks, Owner);
    }
    let target = if req.kind == KIND_X402 {
        normalize_resource_url(&req.resource).ok()
    } else {
        None
    };
    if req.kind != policy::KIND_TRANSFER && target.is_none() {
        unverified(&mut risks, Resource);
    }
    let info = RequestInfo {
        kind: &req.kind,
        token: &req.token,
        to: &req.to,
        amount: &req.amount,
        target: target.as_ref(),
    };
    match check_burst_and_amount(scope, &info, now) {
        Ok(burst) => {
            evidence.extend(burst.evidence);
            if let Some(secs) = burst.repeat {
                risks.push(Risk::Repeat { secs });
            }
            if let Some((secs, amount)) = burst.other_amount {
                risks.push(Risk::AmountChanged { secs, amount });
            }
            if burst.count >= policy::RAPID_MAX {
                risks.push(Risk::Rapid {
                    count: burst.count,
                    mins: policy::REPEAT_WINDOW_SECS / 60,
                });
            }
            if burst.unreadable {
                unverified(&mut risks, History);
            }
        }
        Err(()) => unverified(&mut risks, History),
    }

    let history = OwnerHistory::read(scope, now);
    if history.owner_error {
        unverified(&mut risks, Owner);
    }
    if history.history_error {
        unverified(&mut risks, History);
    }
    let to = policy::normalize_evm_address(&req.to).unwrap_or_default();
    let origin = target.as_ref().map(|(o, _)| o.as_str());
    if let Some(origin) = origin {
        // 표시용 내역과 따로 지키는 고정 목록을 각각 독립 조회해 한쪽이 깨져도 다른 쪽 경고를 유지한다.
        let mut known = std::collections::BTreeMap::new();
        let mut degraded = false;
        match history.known_pay_tos(origin) {
            Ok(from_history) => known.extend(from_history),
            Err(()) => degraded = true,
        }
        match crate::history::pins::known(scope.chain_id, &scope.root_owner, origin) {
            Ok(lookup) => {
                if lookup.incomplete {
                    degraded = true;
                }
                for (addr, id) in lookup.known {
                    known.entry(addr).or_insert(id);
                }
            }
            Err(()) => degraded = true,
        }
        if degraded {
            unverified(&mut risks, History);
        }
        if !known.is_empty() && !known.contains_key(&to) {
            evidence.extend(known.iter().map(|(addr, id)| format!("pay:{addr}:{id}")));
            risks.push(Risk::PayToChanged {
                host: policy::sanitize_display_label(policy::origin_host(origin), 80),
                more: known.len().saturating_sub(3),
                known: known.into_keys().take(3).collect(),
            });
        }
    }
    match similar::inspect(&to, scope, &history) {
        Ok(found) => {
            evidence.extend(found.evidence);
            if !found.matches.is_empty() {
                risks.push(Risk::SimilarAddress {
                    matches: found.matches,
                });
            }
            if found.trusted_error {
                unverified(&mut risks, Trusted);
            }
            if found.corpus_error {
                unverified(&mut risks, Corpus);
            }
        }
        Err(_) => unverified(&mut risks, Corpus),
    }
    taint_risks(&mut risks, req, scope, origin, now);
    let request_digest = review::request_digest(req);
    let review_id = review::compute_review_id(
        &request_digest,
        epoch,
        policy_epoch,
        scope,
        &to,
        &risks,
        &evidence,
    );
    RiskReport {
        review_id,
        request_digest,
        risks,
    }
}

fn pending(id: &str) -> Result<PaymentRequest, String> {
    super::visible_request()
        .filter(|r| r.id == id && super::secs_left(r, now_secs()) > 0)
        .ok_or_else(|| "REVIEW_CHANGED".into())
}

#[tauri::command]
pub(crate) fn payment_risks(id: String) -> Result<RiskReport, String> {
    payment_risks_with(&id, |req, scope, now| {
        assess_with_policy_epoch(req, scope, now, FINANCE_GATE.policy_epoch())
    })
}

pub(crate) fn payment_risks_with(
    id: &str,
    evaluate: impl FnOnce(&PaymentRequest, &GuardScope, u64) -> RiskReport,
) -> Result<RiskReport, String> {
    let req = pending(id)?;
    let policy_epoch = FINANCE_GATE.policy_epoch();
    let epoch = FINANCE_GATE.wallet_epoch();
    let scope = GuardScope::active()?;
    if !matches_scope(&req, &scope) {
        return Err("REVIEW_CHANGED".into());
    }
    policy::normalize_evm_address(&req.to)?;
    let report = evaluate(&req, &scope, now_secs());
    if scope != GuardScope::active()?
        || policy_epoch != FINANCE_GATE.policy_epoch()
        || epoch != FINANCE_GATE.wallet_epoch()
        || !review::same_pending(&req, &pending(id)?)
    {
        return Err("REVIEW_CHANGED".into());
    }
    Ok(report)
}
