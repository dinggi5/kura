use super::{auth_settled_by, HistoryEntry, Verdict, CALL_WAIT, SIGN_VALID_SECS};
use crate::chain::IEIP3009;
use alloy::primitives::{Address, B256};
use alloy::providers::Provider;
use alloy::rpc::types::{Filter, Log, TransactionReceipt};
use alloy::sol_types::SolEvent;
use std::future::IntoFuture;
use tokio::time::{timeout, timeout_at, Instant};

const USED: B256 = IEIP3009::AuthorizationUsed::SIGNATURE_HASH;
const CANCELED: B256 = IEIP3009::AuthorizationCanceled::SIGNATURE_HASH;
const CHUNK: u64 = 1_000;
const MARGIN: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthEvidence {
    Used,
    Canceled,
    Inconclusive,
}

pub(super) struct RpcBudget {
    remaining: u8,
    deadline: Instant,
    rate_limited: bool,
}

impl RpcBudget {
    pub(super) fn new() -> Self {
        Self::starting_at(Instant::now())
    }

    pub(super) fn starting_at(start: Instant) -> Self {
        Self {
            remaining: 20,
            deadline: start + CALL_WAIT,
            rate_limited: false,
        }
    }

    pub(super) fn note_error(&mut self, error: &str) {
        let msg = error.to_ascii_lowercase();
        self.rate_limited |=
            msg.contains("429") || msg.contains("rate limit") || msg.contains("too many requests");
    }

    async fn extra<T, E: std::fmt::Display>(
        &mut self,
        call: impl IntoFuture<Output = Result<T, E>>,
    ) -> Result<T, RpcFailure> {
        if self.rate_limited || self.remaining == 0 || Instant::now() >= self.deadline {
            return Err(RpcFailure::Stop);
        }
        self.remaining -= 1;
        match timeout_at(self.deadline, call).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(e)) => {
                let msg = e.to_string().to_ascii_lowercase();
                self.note_error(&msg);
                if !self.rate_limited
                    && (msg.contains("range")
                        || msg.contains("too large")
                        || msg.contains("too many results")
                        || msg.contains("limit the query"))
                {
                    Err(RpcFailure::Range)
                } else {
                    Err(RpcFailure::Stop)
                }
            }
            Err(_) => Err(RpcFailure::Stop),
        }
    }
}

enum RpcFailure {
    Range,
    Stop,
}

pub(super) fn verify_auth_log(
    log: &Log,
    usdc: Address,
    authorizer: Address,
    nonce: B256,
    range: Option<(u64, u64)>,
) -> AuthEvidence {
    let [sig, owner, key] = log.topics() else {
        return AuthEvidence::Inconclusive;
    };
    if log.removed
        || log.address() != usdc
        || *owner != authorizer.into_word()
        || *key != nonce
        || !log.data().data.is_empty()
        || range.is_some_and(|(lo, hi)| !log.block_number.is_some_and(|n| (lo..=hi).contains(&n)))
    {
        return AuthEvidence::Inconclusive;
    }
    match *sig {
        USED => AuthEvidence::Used,
        CANCELED => AuthEvidence::Canceled,
        _ => AuthEvidence::Inconclusive,
    }
}

struct Authorization {
    usdc: Address,
    authorizer: Address,
    nonce: B256,
}

impl Authorization {
    fn evidence(&self, logs: &[Log], range: (u64, u64)) -> AuthEvidence {
        let mut result = AuthEvidence::Inconclusive;
        for log in logs {
            match verify_auth_log(log, self.usdc, self.authorizer, self.nonce, Some(range)) {
                AuthEvidence::Used => return AuthEvidence::Used,
                AuthEvidence::Canceled => result = AuthEvidence::Canceled,
                AuthEvidence::Inconclusive => {}
            }
        }
        result
    }

    async fn scan(
        &self,
        provider: &impl Provider,
        budget: &mut RpcBudget,
        mut lo: u64,
        hi: u64,
    ) -> Result<AuthEvidence, RpcFailure> {
        let mut chunk = CHUNK;
        let mut result = AuthEvidence::Inconclusive;
        loop {
            let end = lo.saturating_add(chunk - 1).min(hi);
            let filter = Filter::new()
                .address(self.usdc)
                .event_signature(vec![USED, CANCELED])
                .topic1(self.authorizer.into_word())
                .topic2(self.nonce)
                .from_block(lo)
                .to_block(end);
            let logs = match budget.extra(provider.get_logs(&filter)).await {
                Ok(logs) => logs,
                Err(RpcFailure::Range) if end > lo => {
                    chunk = (end - lo).div_ceil(2);
                    continue;
                }
                Err(e) => return Err(e),
            };
            // 취소를 발견해도 나머지 구간에서 사용 기록이 나오면 환급하지 않는다.
            match self.evidence(&logs, (lo, end)) {
                AuthEvidence::Used => return Ok(AuthEvidence::Used),
                AuthEvidence::Canceled => result = AuthEvidence::Canceled,
                AuthEvidence::Inconclusive => {}
            }
            if end == hi {
                return Ok(result);
            }
            lo = end + 1;
        }
    }

    fn receipt_evidence(
        &self,
        receipt: &TransactionReceipt,
        hash: B256,
        head: u64,
    ) -> AuthEvidence {
        let Some(n) = receipt.block_number.filter(|n| *n <= head) else {
            return AuthEvidence::Inconclusive;
        };
        if !receipt.status()
            || receipt.transaction_hash != hash
            || receipt
                .logs()
                .iter()
                .any(|log| log.transaction_hash.is_some_and(|tx| tx != hash))
        {
            return AuthEvidence::Inconclusive;
        }
        self.evidence(receipt.logs(), (n, n))
    }

    async fn resolve(
        &self,
        provider: &impl Provider,
        budget: &mut RpcBudget,
        (head, ts): (u64, u64),
        entry: &HistoryEntry,
    ) -> Result<AuthEvidence, RpcFailure> {
        let tx = &entry.settle_tx;
        if let Some(hash) = tx
            .parse::<B256>()
            .ok()
            .filter(|_| tx.len() == 66 && tx.starts_with("0x"))
        {
            if let Some(receipt) = budget.extra(provider.get_transaction_receipt(hash)).await? {
                let proof = self.receipt_evidence(&receipt, hash, head);
                if proof != AuthEvidence::Inconclusive {
                    return Ok(proof);
                }
            }
        }

        // Base 블록 간격을 2초로 추정하고 서명 전후에 여유를 둔다.
        let signed = head.saturating_sub(ts.saturating_sub(entry.ts) / 2);
        let start = signed.saturating_sub(MARGIN);
        let end = signed
            .saturating_add(SIGN_VALID_SECS / 2 + MARGIN)
            .min(head);
        let proof = self.scan(provider, budget, start, end).await?;
        if proof != AuthEvidence::Inconclusive || (start == 0 && end == head) {
            return Ok(proof);
        }

        // 취소는 서명 유효 기간 밖에서도 가능하므로 상태가 바뀐 블록을 좁힌다.
        let contract = IEIP3009::new(self.usdc, provider);
        let (mut lo, mut hi) = (0, head);
        while hi - lo >= CHUNK {
            let mid = lo + (hi - lo) / 2;
            let state = contract.authorizationState(self.authorizer, self.nonce);
            if budget.extra(state.call().block(mid.into())).await? {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.scan(provider, budget, lo, hi).await
    }
}

pub(super) async fn confirm(
    provider: &impl Provider,
    budget: &mut RpcBudget,
    usdc: Address,
    authorizer: Address,
    nonce: B256,
    head: (u64, u64),
    entry: &HistoryEntry,
) -> Option<Verdict> {
    if !auth_settled_by(head.1, entry) {
        return None;
    }
    let contract = IEIP3009::new(usdc, provider);
    let state = contract.authorizationState(authorizer, nonce);
    match timeout(CALL_WAIT, state.call().block(head.0.into())).await {
        Ok(Ok(false)) => return Some(Verdict::AuthExpired),
        Ok(Ok(true)) => {}
        Ok(Err(e)) => {
            budget.note_error(&e.to_string());
            return None;
        }
        Err(_) => return None,
    }
    let auth = Authorization {
        usdc,
        authorizer,
        nonce,
    };
    match auth
        .resolve(provider, budget, head, entry)
        .await
        .unwrap_or(AuthEvidence::Inconclusive)
    {
        AuthEvidence::Used => Some(Verdict::AuthUsed),
        AuthEvidence::Canceled => Some(Verdict::AuthCanceled),
        AuthEvidence::Inconclusive => None,
    }
}

/// 최신 블록 번호와 타임스탬프를 조회한다(Base OP 예치 tx 호환을 위해 원시 JSON 사용).
pub(super) async fn latest_block<P: Provider>(provider: &P) -> Option<(u64, u64)> {
    let v: serde_json::Value = tokio::time::timeout(
        CALL_WAIT,
        provider.raw_request("eth_getBlockByNumber".into(), ("latest", false)),
    )
    .await
    .ok()?
    .ok()?;
    let hex = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .and_then(|x| u64::from_str_radix(x.trim_start_matches("0x"), 16).ok())
    };
    Some((hex("number")?, hex("timestamp")?))
}
