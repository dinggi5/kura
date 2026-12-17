// 0x를 제외한 소문자 40자리에서 앞뒤 일치 길이와 서로 다른 자리 수를 센다.
mod corpus;
#[cfg(test)]
mod tests;

use crate::history::corpus::{GuardScope, OwnerHistory};
use crate::ipc::review::address_review_id;
use crate::policy::{
    normalize_evm_address, SIMILAR_MAX_MATCHES, SIMILAR_MAX_TYPO_DIFF, SIMILAR_MIN_EDGE,
    SIMILAR_VANITY_EDGE,
};
use corpus::Corpus;
use serde::Serialize;
use std::cmp::Reverse;

#[derive(Serialize, Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AddressSource {
    Account,
    Trusted,
    Payment,
    Send,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct SimilarMatch {
    pub address: String,
    pub source: AddressSource,
    pub label: String,
    pub prefix_match: u8,
    pub suffix_match: u8,
    pub diff_count: u8,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct SimilarCheck {
    pub matches: Vec<SimilarMatch>,
    pub unreadable: bool,
    pub review_id: String,
}

fn similarity(a: &str, b: &str) -> Option<(u8, u8, u8)> {
    let (a, b) = (&a[2..], &b[2..]);
    let pairs = a.bytes().zip(b.bytes());
    let diff = pairs.clone().filter(|(x, y)| x != y).count();
    if diff == 0 {
        return None;
    }
    let prefix = pairs.clone().take_while(|(x, y)| x == y).count();
    let suffix = pairs.rev().take_while(|(x, y)| x == y).count();
    let edge = |zeros| {
        if zeros {
            SIMILAR_VANITY_EDGE
        } else {
            SIMILAR_MIN_EDGE
        }
    };
    let same_edges = prefix >= edge(a.starts_with("0000") && b.starts_with("0000"))
        && suffix >= edge(a.ends_with("0000") && b.ends_with("0000"));
    (diff <= SIMILAR_MAX_TYPO_DIFF || same_edges).then_some((
        prefix as u8,
        suffix as u8,
        diff as u8,
    ))
}

fn ranked(to: &str, corpus: &Corpus) -> Vec<SimilarMatch> {
    if matches!(
        corpus.addresses.get(to),
        Some((AddressSource::Account, _, _))
    ) {
        return Vec::new();
    }
    let mut matches = corpus
        .addresses
        .iter()
        .filter_map(|(address, (source, label, _))| {
            let (prefix_match, suffix_match, diff_count) = similarity(to, address)?;
            Some(SimilarMatch {
                address: address.clone(),
                source: *source,
                label: label.clone(),
                prefix_match,
                suffix_match,
                diff_count,
            })
        })
        .collect::<Vec<_>>();
    // BTreeMap의 주소 순서를 안정 정렬의 마지막 동률 기준으로 사용한다.
    matches.sort_by_key(|m| {
        (
            m.diff_count,
            Reverse(m.prefix_match + m.suffix_match),
            m.source,
        )
    });
    matches.truncate(SIMILAR_MAX_MATCHES);
    matches
}

pub(crate) struct Findings {
    pub evidence: Vec<String>,
    pub matches: Vec<SimilarMatch>,
    pub trusted_error: bool,
    pub corpus_error: bool,
}

pub(crate) fn inspect(
    to: &str,
    scope: &GuardScope,
    history: &OwnerHistory,
) -> Result<Findings, String> {
    let to = normalize_evm_address(to)?;
    let corpus = Corpus::collect(scope, history);
    let matches = ranked(&to, &corpus);
    let evidence = matches
        .iter()
        .filter_map(|m| {
            let id = &corpus.addresses.get(&m.address)?.2;
            (!id.is_empty()).then(|| format!("similar:{}:{id}", m.address))
        })
        .collect();
    Ok(Findings {
        evidence,
        trusted_error: corpus.trusted_error,
        corpus_error: corpus.corpus_error || history.history_error || history.owner_error,
        matches,
    })
}

/// 주소 입력 단계에는 토큰과 금액이 없다. 최종 검토에서는 실제 두 값을 별도로 결합한다.
pub(crate) fn check_for_scope(address: &str, scope: &GuardScope) -> Result<SimilarCheck, String> {
    let to = normalize_evm_address(address)?;
    let history = OwnerHistory::read(scope, crate::store::now_secs());
    let findings = inspect(&to, scope, &history)?;
    let review_id = address_review_id(scope, &to, &findings);
    Ok(SimilarCheck {
        matches: findings.matches,
        unreadable: findings.corpus_error || findings.trusted_error,
        review_id,
    })
}

#[cfg_attr(not(test), allow(dead_code))] // 명령 등록 전에도 백엔드에서 같은 검사를 호출할 수 있다.
#[tauri::command]
pub(crate) fn check_similar_address(
    address: String,
    chain_id: u64,
    account: u32,
) -> Result<SimilarCheck, String> {
    let epoch = crate::finance::FINANCE_GATE.wallet_epoch();
    let scope = GuardScope::active()?;
    if scope.chain_id != chain_id || scope.account != account {
        return Err("REVIEW_CHANGED".into());
    }
    let result = check_for_scope(&address, &scope)?;
    if scope != GuardScope::active()? || epoch != crate::finance::FINANCE_GATE.wallet_epoch() {
        return Err("REVIEW_CHANGED".into());
    }
    Ok(result)
}
