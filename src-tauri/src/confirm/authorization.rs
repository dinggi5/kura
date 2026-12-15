use super::scan::{Cursor, Phase, RpcBudget, RpcFailure, CHUNK};
use super::{auth_settled_by, HistoryEntry, Verdict, CALL_WAIT, SIGN_VALID_SECS};
use crate::chain::IEIP3009;
use alloy::primitives::{Address, B256};
use alloy::providers::Provider;
use alloy::rpc::types::{Filter, Log, TransactionReceipt};
use alloy::sol_types::SolEvent;
use tokio::time::timeout;

const USED: B256 = IEIP3009::AuthorizationUsed::SIGNATURE_HASH;
const CANCELED: B256 = IEIP3009::AuthorizationCanceled::SIGNATURE_HASH;
const MARGIN: u64 = 600;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AuthEvidence {
    Used { tx: Option<String> },
    Canceled,
    Inconclusive,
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
        USED => AuthEvidence::Used {
            // B256의 전체 바이트를 0x 접두사와 64자리 16진수로 기록한다.
            tx: log.transaction_hash.map(alloy::hex::encode_prefixed),
        },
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
                used @ AuthEvidence::Used { .. } => return used,
                AuthEvidence::Canceled => result = AuthEvidence::Canceled,
                AuthEvidence::Inconclusive => {}
            }
        }
        result
    }

    async fn scan(
        &self,
        provider: &impl Provider,
        budget: &mut RpcBudget<'_>,
        cursor: &mut Cursor,
    ) -> Result<AuthEvidence, RpcFailure> {
        loop {
            let lo = cursor.next_from_block;
            let end = lo.saturating_add(*budget.chunk - 1).min(cursor.end);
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
                    *budget.chunk = (end - lo).div_ceil(2);
                    continue;
                }
                Err(e) => return Err(e),
            };
            // 취소를 발견해도 나머지 구간에서 사용 기록이 나오면 환급하지 않는다.
            match self.evidence(&logs, (lo, end)) {
                used @ AuthEvidence::Used { .. } => return Ok(used),
                AuthEvidence::Canceled => cursor.canceled = true,
                AuthEvidence::Inconclusive => {}
            }
            if end == cursor.end {
                return Ok(if cursor.canceled {
                    AuthEvidence::Canceled
                } else {
                    AuthEvidence::Inconclusive
                });
            }
            cursor.next_from_block = end + 1;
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
        budget: &mut RpcBudget<'_>,
        head: u64,
        entry: &HistoryEntry,
        cursor: &mut Cursor,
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

        if cursor.phase == Phase::Window {
            let proof = self.scan(provider, budget, cursor).await?;
            if proof != AuthEvidence::Inconclusive || (cursor.end == head && cursor.start == 0) {
                return Ok(proof);
            }
            cursor.phase = Phase::Narrow;
            cursor.next_from_block = 0;
            cursor.end = head;
        }

        // 취소는 서명 유효 기간 밖에서도 가능하므로 상태가 바뀐 블록을 좁힌다.
        if cursor.phase == Phase::Narrow {
            let contract = IEIP3009::new(self.usdc, provider);
            while cursor.end - cursor.next_from_block >= CHUNK {
                let mid = cursor.next_from_block + (cursor.end - cursor.next_from_block) / 2;
                let state = contract.authorizationState(self.authorizer, self.nonce);
                match budget.extra(state.call().block(mid.into())).await {
                    Ok(true) => cursor.end = mid,
                    Ok(false) => cursor.next_from_block = mid + 1,
                    Err(RpcFailure::Paused) => return Err(RpcFailure::Paused),
                    // 과거 상태를 읽을 수 없으면 다음 주기에 서명 구간의 로그를 다시 확인한다.
                    Err(RpcFailure::Failed | RpcFailure::Range) => {
                        return Ok(AuthEvidence::Inconclusive)
                    }
                }
            }
            cursor.phase = Phase::Historical;
        }
        self.scan(provider, budget, cursor).await
    }
}

pub(super) async fn confirm(
    provider: &impl Provider,
    budget: &mut RpcBudget<'_>,
    usdc: Address,
    authorizer: Address,
    nonce: B256,
    head: (u64, u64),
    entry: &HistoryEntry,
) -> Option<Verdict> {
    if !auth_settled_by(head.1, entry) {
        return None;
    }
    let key = (usdc, authorizer, nonce);
    let contract = IEIP3009::new(usdc, provider);
    let state = contract.authorizationState(authorizer, nonce);
    match timeout(CALL_WAIT, state.call().block(head.0.into())).await {
        Ok(Ok(false)) => {
            budget.resume(key);
            return Some(Verdict::AuthExpired);
        }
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
    let mut cursor = budget
        .resume(key)
        .filter(|c| c.end <= head.0)
        .unwrap_or_else(|| {
            // Base 블록 간격을 2초로 추정하고 서명 전후에 여유를 둔다.
            let signed = head.0.saturating_sub(head.1.saturating_sub(entry.ts) / 2);
            Cursor {
                phase: Phase::Window,
                start: signed.saturating_sub(MARGIN),
                next_from_block: signed.saturating_sub(MARGIN),
                end: signed
                    .saturating_add(SIGN_VALID_SECS / 2 + MARGIN)
                    .min(head.0),
                canceled: false,
            }
        });
    match auth
        .resolve(provider, budget, head.0, entry, &mut cursor)
        .await
    {
        Ok(AuthEvidence::Used { tx }) => Some(Verdict::AuthUsed { tx }),
        Ok(AuthEvidence::Canceled) => Some(Verdict::AuthCanceled),
        Ok(AuthEvidence::Inconclusive) => None,
        Err(_) => {
            budget.pause(key, entry.ts, cursor);
            None
        }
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
