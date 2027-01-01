// 트랜잭션 서명·제출·멱등 재제출 및 오류 분류(확실한 실패와 불명 상태 분리).
// 채우기·서명과 제출을 분리해 제출 응답 유실 시 한도 오환불과 이중 송금을 막는다.

use super::{
    humanize_chain_error,
    prepare::{self, Intent},
};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::FinancePermit;
use crate::history::log_attempt;
use crate::i18n::{tf, ts};
use crate::limits::{ledger::Reservation, refund_reservation};
use crate::seal::gate::VerifiedPolicy;
#[cfg(test)]
use crate::simulate::transfer::checked_transfer;
use crate::simulate::transfer::CheckedTransfer;
use crate::simulate::SimError;
use crate::tokens::Token;
use alloy::network::TransactionResponse;
use alloy::primitives::Address;
#[cfg(not(test))]
use alloy::providers::Provider;
#[cfg(test)]
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;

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

impl From<SimError> for SendError {
    fn from(e: SimError) -> Self {
        Self::Failed(e.to_string())
    }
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

use super::fault::{classify_send_error, SendFault};

/// 트랜잭션을 채워 서명하고 제출한다. 한도 환불과 내역 마무리는 호출자가 담당한다.
pub(crate) async fn broadcast(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    signer: &PrivateKeySigner,
    checked: CheckedTransfer,
    journal: &Journal<'_>,
    req: Option<&crate::ipc::PaymentRequest>,
) -> Result<String, SendError> {
    if checked.intent != journal.intent(active_chain(), signer.address())? {
        return Err(SimError::INVALID_TX.into());
    }
    submit(
        signer,
        checked,
        &journal.token,
        || policy.validate_payment(permit, req),
        |h| journal.signed(&signer.address().to_string(), h),
    )
    .await
}

/// 한도 예약이 있는 자산과, 가격을 몰라 예약 없이 보내는 등록 토큰을 나눈다.
enum Booking<'a> {
    Reserved(&'a Reservation),
    Token(&'a Token),
}

/// 송금 제출과 거래 내역을 연결하는 저널.
/// 서명 직후·제출 직전에 "unknown"+해시로 선기록(`signed`)해 제출 중 앱이 종료돼도
/// 체인 확인(`confirm`)이 해시로 최종 상태를 추적할 수 있게 한다.
pub(crate) struct Journal<'a> {
    booking: Booking<'a>,
    from: String,
    pub(crate) token: String,
    to: String,
    amt: String,
    tag: Option<&'a crate::history::AgentTag>,
    id: std::sync::Mutex<Option<String>>,
}

impl<'a> Journal<'a> {
    pub(crate) fn new(
        from: &str,
        token: &str,
        to: &str,
        amt: &str,
        reservation: &'a Reservation,
        tag: Option<&'a crate::history::AgentTag>,
    ) -> Self {
        Journal {
            from: from.into(),
            token: token.into(),
            to: to.into(),
            amt: amt.into(),
            booking: Booking::Reserved(reservation),
            tag,
            id: std::sync::Mutex::new(None),
        }
    }

    pub(super) fn for_token(from: Address, token: &'a Token, to: &str, amt: String) -> Self {
        Journal {
            from: from.to_string(),
            token: token.symbol.clone(),
            to: to.into(),
            amt,
            booking: Booking::Token(token),
            tag: None,
            id: std::sync::Mutex::new(None),
        }
    }

    /// 내역에 남길 값으로 의도를 다시 만들어 서명할 거래와 기록이 어긋나지 않게 한다.
    fn intent(&self, chain: ChainConfig, from: Address) -> Result<Intent, SimError> {
        match self.booking {
            Booking::Reserved(_) => Intent::parse(chain, from, &self.token, &self.to, &self.amt),
            Booking::Token(token) => Intent::erc20(chain, from, token, &self.to, &self.amt),
        }
    }

    /// 제출 전 선기록을 수행한다. false 를 반환하면 호출자는 제출을 중단해야 한다.
    fn signed(&self, from: &str, hash: &str) -> bool {
        let logged = match self.booking {
            Booking::Reserved(reservation) => crate::history::log_pending_tagged(
                from,
                &self.token,
                &self.to,
                &self.amt,
                hash,
                reservation,
                self.tag,
            ),
            Booking::Token(token) => {
                crate::history::log_token_pending(from, token, &self.to, &self.amt, hash)
            }
        };
        // 디스크 동기화 실패(InPlace)여도 파일에 기록된 id 를 보관해 `finish("failed")` 로 정리한다.
        let (id, ok) = match logged {
            Ok(id) => (Some(id), true),
            Err(id) => (id, false),
        };
        *self.id.lock().unwrap_or_else(|e| e.into_inner()) = id;
        ok
    }

    fn finish(&self, status: &str, detail: &str) {
        let id = self.id.lock().unwrap_or_else(|e| e.into_inner()).take();
        let reservation = match self.booking {
            Booking::Reserved(reservation) => reservation,
            Booking::Token(token) => {
                let id = id.as_deref();
                return crate::history::finish_token_pending(
                    id, token, &self.to, &self.amt, status, detail,
                );
            }
        };
        match id {
            Some(id) => crate::history::finish_pending(
                &id,
                &self.token,
                &self.to,
                &self.amt,
                status,
                detail,
            ),
            None if status == "refund_pending" => crate::history::log_refund_pending_tagged(
                &self.from,
                &self.token,
                &self.to,
                &self.amt,
                detail,
                reservation,
                self.tag,
            ),
            None => log_attempt(&self.token, &self.to, &self.amt, status, detail),
        }
    }
}

/// `broadcast` 내부 구현(테스트에서 가짜 RPC 와 잠금 검사 함수를 주입하기 위해 분리).
/// 채우기 완료 뒤와 재제출 직전에 `validate` 를 다시 확인해 진행 중 켠 긴급 잠금을 반영한다.
#[cfg(test)]
pub(super) async fn broadcast_via(
    rpc: &str,
    signer: &PrivateKeySigner,
    tx: TransactionRequest,
    token: &str,
    validate: impl Fn() -> Result<(), String>,
    on_signed: impl FnOnce(&str) -> bool,
) -> Result<String, SendError> {
    let chain = active_chain();
    let asset = if token == "USDC" {
        prepare::Asset::Usdc
    } else {
        prepare::Asset::Eth
    };
    let intent = Intent::read(chain, signer.address(), asset, tx)?;
    let checked = Box::pin(checked_transfer(rpc, chain, intent, None)).await?;
    submit(signer, checked, token, validate, on_signed).await
}

async fn submit(
    signer: &PrivateKeySigner,
    checked: CheckedTransfer,
    token: &str,
    validate: impl Fn() -> Result<(), String>,
    on_signed: impl FnOnce(&str) -> bool,
) -> Result<String, SendError> {
    validate()?;
    let (mut provider, url, policy_epoch, envelope, raw) = prepare::sign(signer, checked).await?;
    let hash = envelope.tx_hash().to_string();
    let unknown = |why| SendError::Unknown {
        msg: unknown_send_message(&hash, why),
        hash: hash.clone(),
    };
    // 제출 직전 tx 해시를 내역에 선기록한다. 기록 실패 시 크래시 유실을 막기 위해 제출하지 않는다.
    if !on_signed(&hash) {
        return Err(SendError::Failed(
            ts!(
                "내역에 기록하지 못해 보내지 않았습니다. 아무것도 보내지 않았습니다 — 디스크 공간을 확인하십시오.",
                "Couldn't write to the history, so nothing was sent. Check your disk space."
            )
            .into(),
        ));
    }
    // 선기록 대기 중 켜진 긴급 잠금을 한 번 더 확인한다.
    validate()?;

    let expected = *envelope.tx_hash();
    let send = |p: &crate::simulate::rpc::Rpc| {
        let p = p.clone();
        let raw = raw.as_slice();
        async move {
            let reply = p.send_raw_transaction(raw).await?;
            #[cfg(not(test))]
            let reply = *reply.tx_hash();
            Ok::<_, alloy::providers::transport::TransportError>(reply)
        }
    };
    match tokio::time::timeout(SEND_WAIT, send(&provider)).await {
        Ok(Ok(received)) if received == expected => return Ok(hash),
        Ok(Ok(_)) => return Err(unknown("HASH_MISMATCH")),
        Ok(Err(e)) if classify_send_error(&e) == SendFault::Rejected => {
            return Err(SendError::Failed(humanize_chain_error(
                &e.to_string(),
                token,
            )));
        }
        Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
            crate::simulate::rpc::reset_submit_provider(&mut provider, &url, policy_epoch);
        }
        Err(_) => crate::simulate::rpc::reset_submit_provider(&mut provider, &url, policy_epoch),
        Ok(Err(_)) => {}
    }
    // 이미 제출한 바이트만 재사용한다. 응답이 다른 거래를 가리키면 더 진행하지 않는다.
    if validate().is_err() {
        return Err(unknown("SUBMISSION_UNKNOWN"));
    }
    match tokio::time::timeout(LOOKUP_WAIT, provider.get_transaction_by_hash(expected)).await {
        Ok(Ok(Some(tx))) if tx.tx_hash() == expected => return Ok(hash),
        Ok(Ok(Some(_))) => return Err(unknown("HASH_MISMATCH")),
        Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
            crate::simulate::rpc::reset_submit_provider(&mut provider, &url, policy_epoch);
        }
        Err(_) => crate::simulate::rpc::reset_submit_provider(&mut provider, &url, policy_epoch),
        _ => {}
    }
    if validate().is_ok() {
        match tokio::time::timeout(SEND_WAIT, send(&provider)).await {
            Ok(Ok(received)) if received == expected => return Ok(hash),
            Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
                crate::rpc_pool::invalidate_url(&url, policy_epoch);
            }
            Err(_) => crate::rpc_pool::invalidate_url(&url, policy_epoch),
            _ => {}
        }
    }
    Err(unknown("SUBMISSION_UNKNOWN"))
}

/// 불명 상태 시 사용자·AI 에 반환하는 안내 문구.
pub(crate) fn unknown_send_message(hash: &str, why: &str) -> String {
    tf!(
        "전송이 체인에 들어갔는지 확인하지 못했습니다({why}). tx {hash} — 나갔을 수 있으니 **다시 보내기 전에** 익스플로러나 내역에서 먼저 확인하십시오.",
        "Couldn't confirm whether the transfer reached the chain ({why}). tx {hash} — it may have gone through, so check the explorer or history **before sending again**."
    )
}

/// 제출 결과를 내역과 한도에 반영한다(모든 송금 자산 공용, 등록 토큰은 환불할 예약이 없다).
/// - 성공: 내역 "sent" 기록(사용액은 선예약 유지)
/// - 확실한 실패: 선예약 한도 환불 + 내역 "failed"
/// - 불명: 이중 송금 방지를 위해 한도 미환불 + 내역 "unknown" + OS 알림
pub(crate) async fn settle_broadcast(
    sent: Result<String, SendError>,
    journal: &Journal<'_>,
) -> Result<String, SendError> {
    match sent {
        Ok(hash) => {
            journal.finish("sent", &hash);
            Ok(hash)
        }
        Err(SendError::Failed(msg)) => {
            let status = match journal.booking {
                Booking::Reserved(r) if refund_reservation(r).await.is_err() => "refund_pending",
                _ => "failed",
            };
            journal.finish(status, "TRANSFER_FAILED");
            Err(SendError::Failed(msg))
        }
        Err(SendError::Unknown { hash, msg }) => {
            journal.finish("unknown", &hash);
            #[cfg(not(test))]
            crate::notify::show_notification(
                ts!("전송 확인 필요", "Transfer needs checking"),
                ts!(
                    "보낸 결제가 체인에 들어갔는지 확인하지 못했습니다. 다시 보내기 전에 내역을 먼저 확인하십시오.",
                    "A payment's arrival on-chain couldn't be confirmed. Check the history before sending again."
                ),
            );
            Err(SendError::Unknown { hash, msg })
        }
    }
}
