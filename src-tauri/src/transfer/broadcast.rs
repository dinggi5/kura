// 트랜잭션 서명·제출·멱등 재제출 및 오류 분류(확실한 실패와 불명 상태 분리).
// 채우기·서명과 제출을 분리해 제출 응답 유실 시 한도 오환불과 이중 송금을 막는다.

use super::humanize_chain_error;
use crate::chain::active_chain;
use crate::finance::{FinancePermit, FINANCE_GATE};
use crate::history::log_attempt;
use crate::i18n::{tf, ts};
use crate::limits::{ledger::Reservation, refund_reservation};
use crate::lock::is_locked;
use crate::settings::{effective_rpc, redact_urls};
use alloy::network::{EthereumWallet, TransactionBuilder};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;

/// 채우기·서명 단계 타임아웃(초과 시 미전송 = 확실한 실패).
const FILL_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// raw tx 제출 단계 타임아웃(초과 시 전송 여부 불명).
const SEND_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// 불명 시 tx 해시 조회 타임아웃.
const LOOKUP_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// 송금 실패 유형. 불명(`Unknown`)을 일반 실패와 분리해 한도 오환불과 이중 송금을 막는다.
#[derive(Debug)]
pub(crate) enum SendError {
    /// 미전송 확정 — 한도를 환불하고 재시도할 수 있다.
    Failed(String),
    /// 제출 후 결과 미확인 — 한도를 환불하지 않으며 재전송 시 이중 송금 위험이 있다.
    Unknown { hash: String, msg: String },
}

impl From<String> for SendError {
    fn from(e: String) -> Self {
        SendError::Failed(e)
    }
}

impl From<&str> for SendError {
    fn from(e: &str) -> Self {
        SendError::Failed(e.to_string())
    }
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::Failed(m) => f.write_str(m),
            SendError::Unknown { msg, .. } => f.write_str(msg),
        }
    }
}

/// raw tx 제출 오류 분류.
#[derive(Debug, PartialEq)]
pub(super) enum SendFault {
    /// 노드가 명시적으로 거절했거나 전송 전 로컬에서 실패(미전송 확정).
    Rejected,
    /// 노드가 이미 동일 tx 를 보유 중(전송 성공과 동등).
    AlreadyKnown,
    /// 노드 도달·처리 여부를 알 수 없음(연결 끊김·5xx·중계 타임아웃 등).
    Unknown,
}

/// 전송 오류를 `Rejected` / `AlreadyKnown` / `Unknown` 으로 분류한다.
/// 노드의 명시적 거절과 요청 처리 전 4xx 만 `Rejected` 로 보고, 게이트웨이 5xx·중계 타임아웃·
/// 전송 계층 오류는 보수적으로 `Unknown` 으로 분류한다.
pub(super) fn classify_send_error(e: &alloy::providers::transport::TransportError) -> SendFault {
    use alloy::providers::transport::{RpcError, TransportErrorKind};
    match e {
        RpcError::ErrorResp(p) => {
            let m = p.message.to_lowercase();
            // geth/reth/erigon "already known", nethermind "AlreadyKnown", besu "Known transaction".
            if m.contains("already known") || m.contains("alreadyknown") || known_tx_word(&m) {
                SendFault::AlreadyKnown
            } else if p.code == -32603 || ambiguous_error_text(&m) {
                // 중계 게이트웨이의 내부 오류(-32603)·타임아웃은 하위 노드에 tx 가 전달된 뒤일 수 있다.
                SendFault::Unknown
            } else {
                SendFault::Rejected
            }
        }
        RpcError::SerError(_) | RpcError::LocalUsageError(_) | RpcError::UnsupportedFeature(_) => {
            SendFault::Rejected
        }
        // 408(Request Timeout)·499(Client Closed)는 하위 노드 도달 여부를 알 수 없어 Unknown 처리.
        RpcError::Transport(TransportErrorKind::HttpError(h))
            if (400..500).contains(&h.status) && h.status != 408 && h.status != 499 =>
        {
            SendFault::Rejected
        }
        _ => SendFault::Unknown,
    }
}

/// "known transaction" 을 단어 경계로 매칭한다("unknown transaction" 오탐 방지).
fn known_tx_word(m: &str) -> bool {
    m.match_indices("known transaction").any(|(i, _)| {
        !m[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric())
    })
}

/// 중계 타임아웃·내부 오류 등 전송 여부를 알 수 없는 에러 문구인지 검사한다.
fn ambiguous_error_text(m: &str) -> bool {
    [
        "timeout",
        "timed out",
        "internal error",
        "internal server",
        "upstream",
        "unavailable",
        "gateway",
    ]
    .iter()
    .any(|k| m.contains(k))
}

/// 트랜잭션을 채워 서명하고 제출한다. 한도 환불과 내역 마무리는 호출자가 담당한다.
/// alloy 채우기 future 타입 깊이를 줄이기 위해 호출자는 `Box::pin` 으로 감싼다.
pub(crate) async fn broadcast(
    permit: &FinancePermit<'_>,
    require_session: bool,
    signer: &PrivateKeySigner,
    tx: TransactionRequest,
    journal: &Journal<'_>,
) -> Result<String, SendError> {
    let blocked = || {
        is_locked()
            || FINANCE_GATE
                .validate_before_commit(permit, require_session)
                .is_err()
    };
    broadcast_via(&effective_rpc(), signer, tx, &journal.token, blocked, |h| {
        journal.signed(&signer.address().to_string(), h)
    })
    .await
}

/// 송금 제출과 거래 내역을 연결하는 저널.
/// 서명 직후·제출 직전에 "unknown"+해시로 선기록(`signed`)해 제출 중 앱이 종료돼도
/// 체인 확인(`confirm`)이 해시로 최종 상태를 추적할 수 있게 한다.
pub(crate) struct Journal<'a> {
    pub(crate) token: String,
    to: String,
    amt: String,
    reservation: Option<&'a Reservation>,
    id: std::sync::Mutex<Option<String>>,
}

impl<'a> Journal<'a> {
    pub(crate) fn new(token: &str, to: &str, amt: &str, reservation: &'a Reservation) -> Self {
        Journal {
            token: token.into(),
            to: to.into(),
            amt: amt.into(),
            reservation: Some(reservation),
            id: std::sync::Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(super) fn unrecorded(token: &str) -> Self {
        Journal {
            token: token.into(),
            to: String::new(),
            amt: String::new(),
            reservation: None,
            id: std::sync::Mutex::new(None),
        }
    }

    /// 제출 전 선기록을 수행한다. false 를 반환하면 호출자는 제출을 중단해야 한다.
    fn signed(&self, from: &str, hash: &str) -> bool {
        let Some(reservation) = self.reservation else {
            return true;
        };
        // 디스크 동기화 실패(InPlace)여도 파일에 기록된 id 를 보관해 `finish("failed")` 로 정리한다.
        let (id, ok) = match crate::history::log_pending(
            from,
            &self.token,
            &self.to,
            &self.amt,
            hash,
            reservation,
        ) {
            Ok(id) => (Some(id), true),
            Err(id) => (id, false),
        };
        *self.id.lock().unwrap_or_else(|e| e.into_inner()) = id;
        ok
    }

    fn finish(&self, status: &str, detail: &str) {
        if self.reservation.is_none() {
            return;
        }
        let id = self.id.lock().unwrap_or_else(|e| e.into_inner()).take();
        match id {
            Some(id) => crate::history::finish_pending(
                &id,
                &self.token,
                &self.to,
                &self.amt,
                status,
                detail,
            ),
            None => log_attempt(&self.token, &self.to, &self.amt, status, detail),
        }
    }
}

/// 제출 직전 긴급 잠금 감지 시 반환하는 오류.
fn locked_before_submit() -> SendError {
    SendError::Failed(
        ts!(
            "잠금 또는 세션 변경으로 송금을 중단했어요. 아무것도 보내지 않았습니다.",
            "The lock or session changed before submission. Nothing was sent."
        )
        .into(),
    )
}

/// `broadcast` 내부 구현(테스트에서 가짜 RPC 와 잠금 검사 함수를 주입하기 위해 분리).
/// 채우기 완료 뒤와 재제출 직전에 `locked` 를 다시 확인해 진행 중 켠 긴급 잠금을 반영한다.
pub(super) async fn broadcast_via(
    rpc: &str,
    signer: &PrivateKeySigner,
    tx: TransactionRequest,
    token: &str,
    locked: impl Fn() -> bool,
    on_signed: impl FnOnce(&str) -> bool,
) -> Result<String, SendError> {
    use alloy::network::eip2718::Encodable2718;

    // `fill()` 호출을 위해 구체 Provider 타입이 필요하므로 여기서 직접 생성한다.
    let provider = ProviderBuilder::new()
        .wallet(EthereumWallet::from(signer.clone()))
        .connect(rpc)
        .await
        .map_err(|e| {
            SendError::Failed(tf!(
                "RPC 연결 실패: {}",
                "Couldn't reach the RPC server: {}",
                redact_urls(&e.to_string())
            ))
        })?;
    let humanize =
        |e: &dyn std::fmt::Display| humanize_chain_error(&redact_urls(&e.to_string()), token);

    // EIP-155 체인 ID 를 선택된 체인으로 명시해 RPC 오설정으로 인한 타 체인 서명을 차단한다.
    let mut tx = tx;
    if tx.chain_id.is_none() {
        tx.set_chain_id(active_chain().chain_id);
    }
    // 1. 채우기·서명(이 단계의 오류는 미전송 확정).
    let filled = match tokio::time::timeout(FILL_WAIT, provider.fill(tx)).await {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return Err(SendError::Failed(humanize(&e))),
        Err(_) => {
            return Err(SendError::Failed(
                ts!(
                "RPC 가 응답하지 않아 전송을 준비하지 못했어요. 아무것도 보내지 않았습니다.",
                "The RPC server didn't answer, so the transfer wasn't prepared. Nothing was sent."
            )
                .into(),
            ))
        }
    };
    let envelope = filled.try_into_envelope().map_err(|_| {
        SendError::Failed(
            ts!(
                "트랜잭션에 서명하지 못했어요. 아무것도 보내지 않았습니다.",
                "Couldn't sign the transaction. Nothing was sent."
            )
            .into(),
        )
    })?;
    let hash = envelope.tx_hash().to_string();
    let raw = envelope.encoded_2718();
    if locked() {
        return Err(locked_before_submit());
    }
    // 제출 직전 tx 해시를 내역에 선기록한다. 기록 실패 시 크래시 유실 방지를 위해 제출하지 않는다.
    if !on_signed(&hash) {
        return Err(SendError::Failed(
            ts!(
                "내역에 기록하지 못해 보내지 않았어요. 아무것도 보내지 않았습니다 — 디스크 공간을 확인하세요.",
                "Couldn't write to the history, so nothing was sent. Check your disk space."
            )
            .into(),
        ));
    }
    // 선기록 대기 중 켜진 긴급 잠금을 한 번 더 확인한다.
    if locked() {
        return Err(locked_before_submit());
    }

    // 2. 제출.
    let why = match tokio::time::timeout(SEND_WAIT, provider.send_raw_transaction(&raw)).await {
        Ok(Ok(_)) => return Ok(hash),
        Ok(Err(e)) => match classify_send_error(&e) {
            SendFault::AlreadyKnown => return Ok(hash),
            SendFault::Rejected => return Err(SendError::Failed(humanize(&e))),
            SendFault::Unknown => redact_urls(&e.to_string()),
        },
        Err(_) => ts!("제출 응답 시간 초과", "no reply to the submission").to_string(),
    };

    // 3. 불명 상태 복구: 해시 조회 후 동일 서명 바이트로 1회 멱등 재제출한다.
    if let Ok(Ok(Some(_))) = tokio::time::timeout(
        LOOKUP_WAIT,
        provider.get_transaction_by_hash(envelope.tx_hash().to_owned()),
    )
    .await
    {
        return Ok(hash);
    }
    // 재제출 직전 긴급 잠금 확인(첫 제출 도달 여부는 불명이므로 Unknown 반환).
    if locked() {
        return Err(SendError::Unknown {
            msg: unknown_send_message(&hash, &why),
            hash,
        });
    }
    match tokio::time::timeout(SEND_WAIT, provider.send_raw_transaction(&raw)).await {
        Ok(Ok(_)) => return Ok(hash),
        Ok(Err(e)) if classify_send_error(&e) == SendFault::AlreadyKnown => return Ok(hash),
        _ => {}
    }
    Err(SendError::Unknown {
        msg: unknown_send_message(&hash, &why),
        hash,
    })
}

/// 불명 상태 시 사용자·AI 에 반환하는 안내 문구.
pub(crate) fn unknown_send_message(hash: &str, why: &str) -> String {
    tf!(
        "전송이 체인에 들어갔는지 확인하지 못했어요({why}). tx {hash} — 나갔을 수 있으니 **다시 보내기 전에** 익스플로러나 내역에서 먼저 확인하세요.",
        "Couldn't confirm whether the transfer reached the chain ({why}). tx {hash} — it may have gone through, so check the explorer or history **before sending again**."
    )
}

/// 제출 결과를 내역과 한도에 반영한다(ETH·USDC 공용).
/// - 성공: 내역 "sent" 기록(사용액은 선예약 유지)
/// - 확실한 실패: 선예약 한도 환불 + 내역 "failed"
/// - 불명: 이중 송금 방지를 위해 한도 미환불 + 내역 "unknown" + OS 알림
pub(crate) async fn settle_broadcast(
    sent: Result<String, SendError>,
    journal: &Journal<'_>,
    reservation: &Reservation,
) -> Result<String, SendError> {
    match sent {
        Ok(hash) => {
            journal.finish("sent", &hash);
            Ok(hash)
        }
        Err(SendError::Failed(msg)) => {
            refund_reservation(reservation).await;
            journal.finish("failed", &msg);
            Err(SendError::Failed(msg))
        }
        Err(SendError::Unknown { hash, msg }) => {
            journal.finish("unknown", &hash);
            crate::notify::show_notification(
                ts!("전송 확인 필요", "Transfer needs checking"),
                ts!(
                    "보낸 결제가 체인에 들어갔는지 확인하지 못했어요. 다시 보내기 전에 내역을 먼저 확인하세요.",
                    "A payment's arrival on-chain couldn't be confirmed. Check the history before sending again."
                ),
            );
            Err(SendError::Unknown { hash, msg })
        }
    }
}
