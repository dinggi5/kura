// 온체인 송금 + 잔액 조회.
// 서명자를 받는 `do_send_*` 코어와 비밀번호 래퍼를 분리해 수동 송금·AI 승인 경로가 공유한다(자율 승인은 USDC만 사용).
// 긴급 잠금·단일/일일 한도·내역·누적 기록은 모두 코어에서 일괄 적용한다.

use crate::i18n::{tf, ts};
use alloy::network::{EthereumWallet, TransactionBuilder};
use alloy::primitives::{
    utils::{format_ether, format_units},
    Address, U256,
};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroizing;

use crate::chain::{active_chain, with_pinned_chain, IERC20};
use crate::history::log_attempt;
use crate::limits::{
    parse_eth_nonneg, parse_limit_eth, parse_limit_usdc, parse_usdc_nonneg, refund_spend, reserve_spend,
};
use crate::lock::read_lock;
use crate::settings::{effective_rpc, read_settings, redact_urls};
use crate::trusted::record_trusted;
use crate::wallet::{active_account_index, unlock_signer, with_pinned_account};
use alloy::sol_types::SolCall;

/// 잔액(십진수 문자열, ETH 가스용 + USDC 결제용).
#[derive(Serialize)]
pub(crate) struct Balances {
    eth: String,
    usdc: String,
}

/// 체인·RPC 에러 문자열에서 흔한 원인을 사용자 안내로 매핑하고 hex data 노이즈를 제거한다.
/// `token`("USDC" | "ETH")은 일반 잔액 부족 메시지를 해당 토큰 문맥에 맞추는 데 사용한다.
pub(crate) fn humanize_chain_error(raw: &str, token: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("transfer amount exceeds balance") {
        return ts!(
            "USDC 잔액이 부족해요. 충전 후 다시 시도하세요.",
            "Not enough USDC. Top up and try again."
        )
        .into();
    }
    if low.contains("insufficient funds") {
        return ts!(
            "ETH가 부족해요(가스 포함). ETH를 조금 충전한 뒤 다시 시도하세요.",
            "Not enough ETH (gas included). Add a little ETH and try again."
        )
        .into();
    }
    // 일반 잔액 부족 메시지는 호출 토큰 문맥에 맞춰 안내한다.
    if low.contains("exceeds balance") {
        return tf!(
            "{token} 잔액이 부족해요. 충전 후 다시 시도하세요.",
            "Not enough {token}. Top up and try again."
        );
    }
    // execution reverted 사유만 추출하고 뒤의 hex data 는 제거한다.
    if let Some(idx) = raw.find("execution reverted:") {
        let after = &raw[idx + "execution reverted:".len()..];
        let reason = after.split(", data:").next().unwrap_or(after).trim();
        if !reason.is_empty() {
            return tf!(
                "전송이 거부됐어요: {reason}",
                "The transfer was rejected: {reason}"
            );
        }
        return ts!(
            "전송이 체인에서 거부됐어요.",
            "The chain rejected the transfer."
        )
        .into();
    }
    // 그 외 에러는 서버 프리픽스와 hex data 를 정리해 반환한다.
    let cleaned = raw
        .split(", data:")
        .next()
        .unwrap_or(raw)
        .replace("server returned an error response: ", "")
        .trim()
        .to_string();
    if cleaned.is_empty() {
        ts!("전송에 실패했어요.", "The transfer failed.").into()
    } else {
        tf!(
            "전송에 실패했어요: {cleaned}",
            "The transfer failed: {cleaned}"
        )
    }
}

/// RPC 가 반환한 체인 ID 가 선택된 체인과 일치하는지 검증한다.
fn rpc_chain_matches(got: u64, want: u64) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    Err(tf!(
        "지정한 RPC 가 다른 체인(id {got})에 붙어 있어요 — 고른 네트워크(id {want})와 달라서 잔액을 보여주지 않아요. 설정에서 RPC 를 비우거나 맞는 주소로 바꾸세요.",
        "The custom RPC is on a different chain (id {got}) than the network you picked (id {want}), so the balance isn't shown. Clear the RPC in Settings or point it at the right chain."
    ))
}

/// 활성 체인에서 ETH 와 USDC 잔액을 병렬 조회한다.
#[tauri::command]
pub(crate) async fn get_balances(addr_hex: String) -> Result<Balances, String> {
    let addr: Address = addr_hex
        .parse()
        .map_err(|e| tf!("주소 파싱 실패: {e}", "Couldn't read that address: {e}"))?;

    let provider = ProviderBuilder::new()
        .connect(&effective_rpc())
        .await
        .map_err(|e| {
            tf!(
                "RPC 연결 실패: {}",
                "Couldn't reach the RPC server: {}",
                redact_urls(&e.to_string())
            )
        })?;

    // 체인 ID 검증·ETH·USDC 잔액을 병렬 조회해 RPC 왕복을 줄이고 다른 체인 RPC 오표시를 차단한다.
    let chain = active_chain();
    let usdc_contract = IERC20::new(chain.usdc_address, &provider);
    let (_, wei, raw): ((), U256, U256) = tokio::try_join!(
        async {
            let got = provider.get_chain_id().await.map_err(|e| {
                tf!(
                    "RPC 체인 확인 실패: {}",
                    "Couldn't check the RPC's chain: {}",
                    redact_urls(&e.to_string())
                )
            })?;
            rpc_chain_matches(got, chain.chain_id)
        },
        async {
            provider.get_balance(addr).await.map_err(|e| {
                tf!(
                    "ETH 잔액 조회 실패: {}",
                    "Couldn't read your ETH balance: {}",
                    redact_urls(&e.to_string())
                )
            })
        },
        async {
            usdc_contract.balanceOf(addr).call().await.map_err(|e| {
                tf!(
                    "USDC 잔액 조회 실패: {}",
                    "Couldn't read your USDC balance: {}",
                    redact_urls(&e.to_string())
                )
            })
        },
    )?;

    let eth = format_ether(wei);
    let usdc = format_units(raw, chain.usdc_decimals).map_err(|e| {
        tf!(
            "USDC 단위 변환 실패: {e}",
            "Couldn't convert the USDC amount: {e}"
        )
    })?;

    Ok(Balances { eth, usdc })
}

/// 받는 주소 문자열을 파싱한다(ETH/USDC 송금·x402 서명 공용).
pub(crate) fn parse_to_addr(to: &str) -> Result<Address, String> {
    to.trim().parse().map_err(|e| {
        tf!(
            "받는 주소가 올바르지 않습니다: {e}",
            "That recipient address isn't valid: {e}"
        )
    })
}

// --- 전송(확실한 실패와 불명 상태 분리) ---
// 채우기·서명과 제출을 분리한다. 서명 완료 시점에 tx 해시가 확정되며, 제출 응답이 유실된 경우
// 한도를 환불하지 않고 불명(`SendError::Unknown`)으로 처리한다.
// 동일 서명 바이트 재제출은 nonce·해시가 같아 멱등하므로 불명 시 1회 해시 조회 후 1회 재제출한다.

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
enum SendFault {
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
fn classify_send_error(e: &alloy::providers::transport::TransportError) -> SendFault {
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
    m.match_indices("known transaction")
        .any(|(i, _)| !m[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric()))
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
    signer: &PrivateKeySigner,
    tx: TransactionRequest,
    journal: &Journal,
) -> Result<String, SendError> {
    // 동시 송금이 같은 nonce 를 채워 덮어쓰거나 거절되는 경합을 막기 위해 앱 내 제출을 직렬화한다.
    let _turn = SUBMIT.lock().await;
    broadcast_via(&effective_rpc(), signer, tx, &journal.token, read_lock, |h| {
        journal.signed(h)
    })
    .await
}

/// 송금 제출과 거래 내역을 연결하는 저널.
/// 서명 직후·제출 직전에 "unknown"+해시로 선기록(`signed`)해 제출 중 앱이 종료돼도
/// 체인 확인(`confirm.rs`)이 해시로 최종 상태를 추적할 수 있게 한다.
pub(crate) struct Journal {
    pub(crate) token: String,
    to: String,
    amt: String,
    reserved_day: u64,
    /// false 이면 내역 파일을 기록하지 않는다(테스트용).
    record: bool,
    id: std::sync::Mutex<Option<String>>,
}

impl Journal {
    /// `reserved_day` 는 한도 예약 일자(`reserve_spend` 반환값)로 환불 기준일에 사용한다.
    pub(crate) fn new(token: &str, to: &str, amt: &str, reserved_day: u64) -> Self {
        Journal {
            token: token.into(),
            to: to.into(),
            amt: amt.into(),
            reserved_day,
            record: true,
            id: std::sync::Mutex::new(None),
        }
    }

    #[cfg(test)]
    fn unrecorded(token: &str) -> Self {
        Journal {
            record: false,
            ..Journal::new(token, "", "", 0)
        }
    }

    /// 제출 전 선기록을 수행한다. false 를 반환하면 호출자는 제출을 중단해야 한다.
    fn signed(&self, hash: &str) -> bool {
        if !self.record {
            return true;
        }
        // 디스크 동기화 실패(InPlace)여도 파일에 기록된 id 를 보관해 `finish("failed")` 로 정리한다.
        let (id, ok) = match crate::history::log_pending(
            &self.token,
            &self.to,
            &self.amt,
            hash,
            self.reserved_day,
        ) {
            Ok(id) => (Some(id), true),
            Err(id) => (id, false),
        };
        *self.id.lock().unwrap_or_else(|e| e.into_inner()) = id;
        ok
    }

    fn finish(&self, status: &str, detail: &str) {
        if !self.record {
            return;
        }
        let id = self.id.lock().unwrap_or_else(|e| e.into_inner()).take();
        match id {
            Some(id) => crate::history::finish_pending(
                &id, &self.token, &self.to, &self.amt, status, detail,
            ),
            None => log_attempt(&self.token, &self.to, &self.amt, status, detail),
        }
    }
}

/// 앱 내 트랜잭션 제출 직렬화 잠금.
static SUBMIT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 제출 직전 긴급 잠금 감지 시 반환하는 오류.
fn locked_before_submit() -> SendError {
    SendError::Failed(
        ts!(
            "보내기 직전에 긴급 잠금이 켜져 멈췄어요. 아무것도 보내지 않았습니다.",
            "Emergency lock turned on right before sending, so it stopped. Nothing was sent."
        )
        .into(),
    )
}

/// `broadcast` 내부 구현(테스트에서 가짜 RPC 와 잠금 검사 함수를 주입하기 위해 분리).
/// 채우기 완료 뒤와 재제출 직전에 `locked` 를 다시 확인해 진행 중 켠 긴급 잠금을 반영한다.
async fn broadcast_via(
    rpc: &str,
    signer: &PrivateKeySigner,
    tx: TransactionRequest,
    token: &str,
    locked: fn() -> bool,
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

/// 현재 진행 중인 수동 송금 수(업데이트 설치의 재시작 차단 기준).
static MANUAL_SENDS: AtomicU64 = AtomicU64::new(0);

/// 수동 송금 구간 가드. 업데이트 설치와 상호 SeqCst 펜스로 경합을 차단한다.
struct ManualSend;

impl ManualSend {
    fn begin() -> Result<Self, String> {
        MANUAL_SENDS.fetch_add(1, Ordering::SeqCst);
        let g = ManualSend;
        if crate::update::installing() {
            return Err(ts!(
                "업데이트를 설치하는 중이에요. 앱이 다시 켜진 뒤 보내세요.",
                "An update is installing. Send once the app has restarted."
            )
            .into());
        }
        Ok(g)
    }
}

impl Drop for ManualSend {
    fn drop(&mut self) {
        MANUAL_SENDS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 보내기 화면을 연 시점의 체인·계정이 현재 활성 값과 일치하는지 검증한다(다중 창 전환 방어).
fn ensure_seen_target(chain_id: u64, account: u32) -> Result<(), String> {
    if chain_id != active_chain().chain_id {
        return Err(ts!(
            "보내기 화면을 연 뒤 네트워크가 바뀌었어요. 아무것도 보내지 않았습니다 — 다시 열어 확인하세요.",
            "The network changed after you opened Send. Nothing was sent — open it again and check."
        )
        .into());
    }
    if account != active_account_index() {
        return Err(ts!(
            "보내기 화면을 연 뒤 계정이 바뀌었어요. 아무것도 보내지 않았습니다 — 다시 열어 확인하세요.",
            "The account changed after you opened Send. Nothing was sent — open it again and check."
        )
        .into());
    }
    Ok(())
}

/// 수동 송금 커맨드가 프론트에 반환하는 오류.
/// `unknown_hash` 가 있으면 송금 여부가 불명이므로 프론트가 닫히지 않고 별도 안내 화면을 유지한다.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManualSendError {
    msg: String,
    unknown_hash: Option<String>,
}

impl From<SendError> for ManualSendError {
    fn from(e: SendError) -> Self {
        match e {
            SendError::Failed(msg) => ManualSendError {
                msg,
                unknown_hash: None,
            },
            SendError::Unknown { hash, msg } => ManualSendError {
                msg,
                unknown_hash: Some(hash),
            },
        }
    }
}

impl From<String> for ManualSendError {
    fn from(msg: String) -> Self {
        ManualSendError {
            msg,
            unknown_hash: None,
        }
    }
}

pub(crate) fn manual_send_in_flight() -> bool {
    MANUAL_SENDS.load(Ordering::SeqCst) > 0
}

/// 비밀번호로 복호화해 활성 체인에서 ETH 를 송금한다.
#[tauri::command]
pub(crate) async fn send_eth(
    password: String,
    to: String,
    amount_eth: String,
    chain_id: u64,
    account: u32,
) -> Result<String, ManualSendError> {
    let _sending = ManualSend::begin()?;
    ensure_seen_target(chain_id, account)?;
    let password = Zeroizing::new(password);
    // 검증한 체인·계정을 작업 단위로 고정해 복호화·RPC 대기 중 설정 변경의 영향을 차단한다.
    with_pinned_chain(
        chain_id,
        with_pinned_account(account, send_eth_pinned(password, to, amount_eth)),
    )
    .await
    .map_err(ManualSendError::from)
}

/// 결제 승인(`approve_payment`)용 ETH 송금 래퍼(`SendError::Unknown` 구분 보존).
pub(crate) async fn send_eth_checked(
    password: String,
    to: String,
    amount_eth: String,
) -> Result<String, SendError> {
    let password = Zeroizing::new(password);
    // 진입 시점의 체인·계정을 작업 단위로 고정한다.
    with_pinned_chain(
        active_chain().chain_id,
        with_pinned_account(
            active_account_index(),
            send_eth_pinned(password, to, amount_eth),
        ),
    )
    .await
}

async fn send_eth_pinned(
    password: Zeroizing<String>,
    to: String,
    amount_eth: String,
) -> Result<String, SendError> {
    let signer = match unlock_signer(&password) {
        Ok(s) => s,
        Err(e) => {
            log_attempt("ETH", to.trim(), amount_eth.trim(), "failed", &e);
            return Err(e.into());
        }
    };
    let to_addr = to.clone();
    let hash = do_send_eth(&signer, to, amount_eth).await?;
    record_trusted(&to_addr); // 비밀번호 승인 성공 시 신뢰 주소로 등록
    Ok(hash)
}

/// ETH 송금 코어(수동 송금과 비밀번호로 승인한 AI 결제 요청 공용). 잠금·한도·내역을 모두 적용한다.
pub(crate) async fn do_send_eth(
    signer: &PrivateKeySigner,
    to: String,
    amount_eth: String,
) -> Result<String, SendError> {
    // 작업 진입 시 체인·계정을 고정해 한도·장부·RPC·내역의 기준을 통일한다.
    with_pinned_chain(
        active_chain().chain_id,
        with_pinned_account(
            active_account_index(),
            do_send_eth_inner(signer, to, amount_eth),
        ),
    )
    .await
}

async fn do_send_eth_inner(
    signer: &PrivateKeySigner,
    to: String,
    amount_eth: String,
) -> Result<String, SendError> {
    let amt = amount_eth.trim();
    let value = parse_eth_nonneg(amt)?;
    if value.is_zero() {
        return Err(ts!(
            "0보다 큰 금액을 입력하세요",
            "Enter an amount greater than 0"
        )
        .into());
    }
    let to_addr = parse_to_addr(&to)?;
    let to = to.trim();

    // 긴급 잠금 확인.
    if read_lock() {
        log_attempt(
            "ETH",
            to,
            amt,
            "blocked",
            ts!("긴급 잠금", "Emergency lock"),
        );
        return Err(ts!(
            "긴급 잠금이 켜져 있어 송금이 차단됐어요. 해제 후 다시 시도하세요.",
            "Emergency lock is on, so the payment was blocked. Turn it off and try again."
        )
        .into());
    }

    // 단일·일일 한도 검사 및 낙관적 선예약(락은 파일 I/O 구간에만 유지).
    let settings = read_settings();
    let single = parse_limit_eth(&settings.single_eth)?;
    let daily = parse_limit_eth(&settings.daily_eth)?;
    let reserved_day = match reserve_spend("ETH", value, single, daily, 18).await {
        Ok(d) => d,
        Err(e) => {
            log_attempt("ETH", to, amt, "blocked", &e);
            return Err(e.into());
        }
    };

    // RPC 전송은 락 밖에서 수행하고, 확실한 실패 시 예약한 날짜의 사용액을 환불한다.
    let tx = TransactionRequest::default()
        .with_to(to_addr)
        .with_value(value);
    let journal = Journal::new("ETH", to, amt, reserved_day);
    let hash = settle_broadcast(
        Box::pin(broadcast(signer, tx, &journal)).await,
        &journal,
        value,
        reserved_day,
    )
    .await?;
    Ok(hash)
}

/// 제출 결과를 내역과 한도에 반영한다(ETH·USDC 공용).
/// - 성공: 내역 "sent" 기록(사용액은 선예약 유지)
/// - 확실한 실패: 선예약 한도 환불 + 내역 "failed"
/// - 불명: 이중 송금 방지를 위해 한도 미환불 + 내역 "unknown" + OS 알림
pub(crate) async fn settle_broadcast(
    sent: Result<String, SendError>,
    journal: &Journal,
    value: U256,
    reserved_day: u64,
) -> Result<String, SendError> {
    let token = journal.token.as_str();
    match sent {
        Ok(hash) => {
            journal.finish("sent", &hash);
            Ok(hash)
        }
        Err(SendError::Failed(msg)) => {
            refund_spend(token, value, reserved_day).await;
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

/// 비밀번호로 복호화해 활성 체인에서 USDC(ERC20) 를 송금한다.
#[tauri::command]
pub(crate) async fn send_usdc(
    password: String,
    to: String,
    amount_usdc: String,
    chain_id: u64,
    account: u32,
) -> Result<String, ManualSendError> {
    let _sending = ManualSend::begin()?;
    ensure_seen_target(chain_id, account)?;
    let password = Zeroizing::new(password);
    // 검증한 체인·계정을 작업 단위로 고정한다.
    with_pinned_chain(
        chain_id,
        with_pinned_account(account, send_usdc_pinned(password, to, amount_usdc)),
    )
    .await
    .map_err(ManualSendError::from)
}

/// 결제 승인(`approve_payment`)용 USDC 송금 래퍼(`SendError::Unknown` 구분 보존).
pub(crate) async fn send_usdc_checked(
    password: String,
    to: String,
    amount_usdc: String,
) -> Result<String, SendError> {
    let password = Zeroizing::new(password);
    // 진입 시점의 체인·계정을 작업 단위로 고정한다.
    with_pinned_chain(
        active_chain().chain_id,
        with_pinned_account(
            active_account_index(),
            send_usdc_pinned(password, to, amount_usdc),
        ),
    )
    .await
}

async fn send_usdc_pinned(
    password: Zeroizing<String>,
    to: String,
    amount_usdc: String,
) -> Result<String, SendError> {
    let signer = match unlock_signer(&password) {
        Ok(s) => s,
        Err(e) => {
            log_attempt("USDC", to.trim(), amount_usdc.trim(), "failed", &e);
            return Err(e.into());
        }
    };
    let to_addr = to.clone();
    let hash = do_send_usdc(&signer, to, amount_usdc).await?;
    record_trusted(&to_addr); // 비밀번호 승인 성공 시 신뢰 주소로 등록
    Ok(hash)
}

/// USDC 송금 코어(수동 송금과 자율 승인 공용). 잠금·한도·내역을 모두 적용한다.
pub(crate) async fn do_send_usdc(
    signer: &PrivateKeySigner,
    to: String,
    amount_usdc: String,
) -> Result<String, SendError> {
    // 작업 진입 시 체인·계정을 고정해 decimals·컨트랙트·RPC·한도·내역 기준을 통일한다.
    with_pinned_chain(
        active_chain().chain_id,
        with_pinned_account(
            active_account_index(),
            do_send_usdc_inner(signer, to, amount_usdc),
        ),
    )
    .await
}

async fn do_send_usdc_inner(
    signer: &PrivateKeySigner,
    to: String,
    amount_usdc: String,
) -> Result<String, SendError> {
    let dec = active_chain().usdc_decimals;
    let amt = amount_usdc.trim();
    let value: U256 = parse_usdc_nonneg(amt, dec)?;
    if value.is_zero() {
        return Err(ts!(
            "0보다 큰 금액을 입력하세요",
            "Enter an amount greater than 0"
        )
        .into());
    }
    let to_addr = parse_to_addr(&to)?;
    let to = to.trim();

    // 긴급 잠금 확인.
    if read_lock() {
        log_attempt(
            "USDC",
            to,
            amt,
            "blocked",
            ts!("긴급 잠금", "Emergency lock"),
        );
        return Err(ts!(
            "긴급 잠금이 켜져 있어 송금이 차단됐어요. 해제 후 다시 시도하세요.",
            "Emergency lock is on, so the payment was blocked. Turn it off and try again."
        )
        .into());
    }

    // 단일·일일 한도 검사 및 낙관적 선예약(락은 파일 I/O 구간에만 유지).
    let settings = read_settings();
    let single: U256 = parse_limit_usdc(&settings.single_usdc, dec)?;
    let daily: U256 = parse_limit_usdc(&settings.daily_usdc, dec)?;
    let reserved_day = match reserve_spend("USDC", value, single, daily, dec).await {
        Ok(d) => d,
        Err(e) => {
            log_attempt("USDC", to, amt, "blocked", &e);
            return Err(e.into());
        }
    };

    // RPC 전송은 락 밖에서 수행하고, 확실한 실패 시 예약한 날짜의 사용액을 환불한다.
    let tx = TransactionRequest::default()
        .with_to(active_chain().usdc_address)
        .with_input(
            IERC20::transferCall {
                to: to_addr,
                amount: value,
            }
            .abi_encode(),
        );
    let journal = Journal::new("USDC", to, amt, reserved_day);
    settle_broadcast(
        Box::pin(broadcast(signer, tx, &journal)).await,
        &journal,
        value,
        reserved_day,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    // RPC 체인 ID 가 선택된 체인과 다르면 오류를 반환한다.
    #[test]
    fn balance_refuses_other_chain_rpc() {
        assert!(rpc_chain_matches(84_532, 84_532).is_ok());
        assert!(rpc_chain_matches(8453, 8453).is_ok());
        assert!(rpc_chain_matches(8453, 84_532).is_err());
        assert!(rpc_chain_matches(1, 8453).is_err());
    }
    use alloy::primitives::address;

    // USDC transfer calldata 가 표준 ERC20 ABI 인코딩(68바이트)과 일치한다.
    #[test]
    fn usdc_transfer_calldata_is_standard() {
        use alloy::sol_types::SolCall;
        let to = address!("0x00000000000000000000000000000000000000Ad");
        let call = IERC20::transferCall {
            to,
            amount: U256::from(1_000_000u64),
        };
        let data = call.abi_encode();
        assert_eq!(&data[..4], &[0xa9, 0x05, 0x9c, 0xbb]);
        assert_eq!(data.len(), 68);
    }

    // 제출 오류가 Rejected / AlreadyKnown / Unknown 으로 정확히 분류된다.
    #[test]
    fn send_errors_split_rejected_from_unknown() {
        use alloy::providers::transport::{RpcError, TransportError, TransportErrorKind};
        let resp = |msg: &str| -> TransportError {
            RpcError::ErrorResp(
                serde_json::from_str(&format!(r#"{{"code":-32000,"message":"{msg}"}}"#)).unwrap(),
            )
        };
        assert_eq!(
            classify_send_error(&resp("nonce too low")),
            SendFault::Rejected
        );
        assert_eq!(
            classify_send_error(&resp("insufficient funds for gas * price + value")),
            SendFault::Rejected
        );
        // 중계 타임아웃·내부 오류·408 -> Unknown.
        for m in ["request timed out", "upstream request timeout", "service unavailable", "Internal error"] {
            assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
        }
        let internal: TransportError = RpcError::ErrorResp(
            serde_json::from_str(r#"{"code":-32603,"message":"boom"}"#).unwrap(),
        );
        assert_eq!(classify_send_error(&internal), SendFault::Unknown);
        assert_eq!(
            classify_send_error(&TransportErrorKind::http_error(408, String::new())),
            SendFault::Unknown
        );
        // 클라이언트별 중복 tx 문구 -> AlreadyKnown.
        for m in ["already known", "AlreadyKnown", "Known transaction: 0xabc"] {
            assert_eq!(
                classify_send_error(&resp(m)),
                SendFault::AlreadyKnown,
                "{m}"
            );
        }
        // "unknown transaction" 은 단어 경계 불일치 -> Rejected.
        for m in ["unknown transaction type", "Unknown transaction"] {
            assert_eq!(classify_send_error(&resp(m)), SendFault::Rejected, "{m}");
        }
        // 4xx -> Rejected, 5xx·연결 오류·빈 응답 -> Unknown.
        assert_eq!(
            classify_send_error(&TransportErrorKind::http_error(429, String::new())),
            SendFault::Rejected
        );
        assert_eq!(
            classify_send_error(&TransportErrorKind::http_error(502, String::new())),
            SendFault::Unknown
        );
        assert_eq!(
            classify_send_error(&TransportErrorKind::custom_str("connection reset")),
            SendFault::Unknown
        );
        assert_eq!(classify_send_error(&RpcError::NullResp), SendFault::Unknown);
    }

    // --- 테스트용 로컬 가짜 JSON-RPC 서버 ---

    #[derive(Clone, Copy)]
    enum Act {
        /// 요청 수신 후 응답 없이 연결 종료.
        Drop,
        Http(u16),
        RpcErr(&'static str),
        Ok,
    }

    struct FakeRpc {
        url: String,
        /// 수신한 raw tx(hex) 목록.
        raws: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    fn fake_rpc(script: Vec<Act>) -> FakeRpc {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let raws = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let raws2 = raws.clone();
        let mut script: std::collections::VecDeque<Act> = script.into();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut st) = stream else { continue };
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") {
                    if st.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    buf.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&buf).to_lowercase();
                let len: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; len];
                let _ = st.read_exact(&mut body);
                let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                let id = req["id"].clone();
                let method = req["method"].as_str().unwrap_or("").to_string();
                let ok = |result: serde_json::Value| serde_json::json!({"jsonrpc":"2.0","id":id,"result":result});
                let reply: Option<(u16, serde_json::Value)> = match method.as_str() {
                    "eth_chainId" => Some((200, ok("0x1".into()))),
                    "eth_getTransactionCount" => Some((200, ok("0x7".into()))),
                    "eth_estimateGas" => Some((200, ok("0x5208".into()))),
                    "eth_gasPrice" | "eth_maxPriorityFeePerGas" => {
                        Some((200, ok("0x3b9aca00".into())))
                    }
                    "eth_feeHistory" => Some((
                        200,
                        ok(serde_json::json!({
                            "oldestBlock":"0x1","baseFeePerGas":["0x3b9aca00","0x3b9aca00"],
                            "gasUsedRatio":[0.5],"reward":[["0x3b9aca00"]]
                        })),
                    )),
                    "eth_getBlockByNumber" => Some((200, ok(serde_json::Value::Null))),
                    // 재제출 경로를 검증하기 위해 해시 조회는 항상 null 을 반환.
                    "eth_getTransactionByHash" => Some((200, ok(serde_json::Value::Null))),
                    "eth_sendRawTransaction" => {
                        let raw = req["params"][0].as_str().unwrap_or("").to_string();
                        raws2.lock().unwrap().push(raw.clone());
                        match script.pop_front().unwrap_or(Act::Drop) {
                            Act::Drop => None,
                            Act::Http(code) => Some((code, serde_json::json!({}))),
                            Act::RpcErr(m) => Some((
                                200,
                                serde_json::json!({"jsonrpc":"2.0","id":id,
                                    "error":{"code":-32000,"message":m}}),
                            )),
                            Act::Ok => {
                                let bytes = alloy::hex::decode(&raw).unwrap();
                                let h = alloy::primitives::keccak256(bytes).to_string();
                                Some((200, ok(h.into())))
                            }
                        }
                    }
                    other => Some((
                        200,
                        serde_json::json!({"jsonrpc":"2.0","id":id,
                            "error":{"code":-32601,"message":format!("fake: {other}")}}),
                    )),
                };
                if let Some((code, v)) = reply {
                    let b = v.to_string();
                    let _ = write!(
                        st,
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    );
                }
            }
        });
        FakeRpc { url, raws }
    }

    fn native_tx() -> TransactionRequest {
        TransactionRequest::default()
            .with_to(Address::from([0x22u8; 20]))
            .with_value(U256::from(1u64))
    }

    // 제출된 raw tx 바이트가 모두 동일하며 해시와 일치하는지 검증한다.
    fn assert_same_raw(f: &FakeRpc, hash: &str, sends: usize) {
        let raws = f.raws.lock().unwrap().clone();
        assert_eq!(raws.len(), sends, "제출 횟수");
        assert!(
            raws.windows(2).all(|w| w[0] == w[1]),
            "재제출은 같은 서명 바이트여야 한다"
        );
        let h = alloy::primitives::keccak256(alloy::hex::decode(&raws[0]).unwrap()).to_string();
        assert_eq!(h, hash, "해시는 제출한 바이트의 것이어야 한다");
    }

    // 첫 제출 응답 유실 후 재제출에서 already known 이면 전송 성공으로 처리한다.
    #[tokio::test]
    async fn lost_reply_then_already_known_is_sent() {
        let f = fake_rpc(vec![Act::Drop, Act::RpcErr("already known")]);
        let signer = PrivateKeySigner::random();
        let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
            .await
            .expect("already known 은 받힌 것이다");
        assert_same_raw(&f, &hash, 2);
    }

    // 채우기 완료 후 제출 직전에 긴급 잠금이 켜져 있으면 제출하지 않고 실패한다.
    #[tokio::test]
    async fn lock_turned_on_before_submit_sends_nothing() {
        let f = fake_rpc(vec![Act::Ok]);
        let signer = PrivateKeySigner::random();
        match broadcast_via(&f.url, &signer, native_tx(), "USDC", || true, |_| true).await {
            Err(SendError::Failed(_)) => {}
            other => panic!("확실한 실패여야 한다: {other:?}"),
        }
        assert!(f.raws.lock().unwrap().is_empty(), "제출이 나갔다");
    }

    // 응답이 두 번 모두 유실되면 tx 해시를 포함한 Unknown 을 반환한다.
    #[tokio::test]
    async fn lost_twice_is_unknown_with_the_hash() {
        let f = fake_rpc(vec![Act::Drop, Act::Drop]);
        let signer = PrivateKeySigner::random();
        let journaled = std::sync::Mutex::new(None::<String>);
        let sent = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |h| {
            *journaled.lock().unwrap() = Some(h.to_string());
            true
        })
        .await;
        match sent {
            Err(SendError::Unknown { hash, msg }) => {
                assert_eq!(journaled.lock().unwrap().as_deref(), Some(hash.as_str()));
                assert!(msg.contains(&hash), "{msg}");
                assert_same_raw(&f, &hash, 2);
            }
            other => panic!("불명이어야 한다: {other:?}"),
        }
    }

    // 게이트웨이 5xx 후 재제출 성공 시 전송 성공으로 처리한다.
    #[tokio::test]
    async fn gateway_error_then_ok_is_sent() {
        let f = fake_rpc(vec![Act::Http(502), Act::Ok]);
        let signer = PrivateKeySigner::random();
        let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
            .await
            .unwrap();
        assert_same_raw(&f, &hash, 2);
    }

    // 첫 제출 불명 뒤 긴급 잠금이 켜지면 재제출하지 않고 Unknown 을 반환한다.
    #[tokio::test]
    async fn lock_between_submits_stops_the_resubmit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn locked_after_first() -> bool {
            CALLS.fetch_add(1, Ordering::SeqCst) >= 2
        }
        let f = fake_rpc(vec![Act::Http(502), Act::Ok]);
        let signer = PrivateKeySigner::random();
        match broadcast_via(&f.url, &signer, native_tx(), "USDC", locked_after_first, |_| true).await {
            Err(SendError::Unknown { .. }) => {}
            other => panic!("불명이어야 한다: {other:?}"),
        }
        assert_eq!(f.raws.lock().unwrap().len(), 1, "재제출하면 안 된다");
    }

    // 내역 선기록 실패 또는 선기록 중 긴급 잠금 발생 시 제출하지 않고 실패한다.
    #[tokio::test]
    async fn lock_during_journal_or_journal_failure_sends_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn locked_after_journal() -> bool {
            CALLS.fetch_add(1, Ordering::SeqCst) >= 1
        }
        let f = fake_rpc(vec![Act::Ok]);
        let signer = PrivateKeySigner::random();
        let r = broadcast_via(&f.url, &signer, native_tx(), "USDC", locked_after_journal, |_| true).await;
        assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
        let r = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| false).await;
        assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
        assert_eq!(f.raws.lock().unwrap().len(), 0, "제출하면 안 된다");
    }

    // 노드의 명시적 거절은 재제출 없이 즉시 실패한다.
    #[tokio::test]
    async fn node_rejection_is_final_and_not_resent() {
        let f = fake_rpc(vec![Act::RpcErr("nonce too low")]);
        let signer = PrivateKeySigner::random();
        match broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true).await {
            Err(SendError::Failed(_)) => {}
            other => panic!("확실한 실패여야 한다: {other:?}"),
        }
        assert_eq!(f.raws.lock().unwrap().len(), 1);
    }

    // RPC 가 다른 체인을 응답해도 고정된 선택 체인 ID 로 EIP-155 서명한다.
    #[tokio::test]
    async fn signs_for_the_selected_chain_not_the_rpcs() {
        use alloy::consensus::{Transaction, TxEnvelope};
        use alloy::network::eip2718::Decodable2718;
        let f = fake_rpc(vec![Act::Ok]);
        let signer = PrivateKeySigner::random();
        let base = crate::chain::BASE_SEPOLIA.chain_id;
        with_pinned_chain(
            base,
            broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true),
        )
        .await
        .unwrap();
        let raw = alloy::hex::decode(&f.raws.lock().unwrap()[0]).unwrap();
        let env = TxEnvelope::decode_2718(&mut raw.as_slice()).unwrap();
        assert_eq!(env.chain_id(), Some(base));
    }

    // 정상 제출은 1회 전송으로 성공한다.
    #[tokio::test]
    async fn plain_success_sends_once() {
        let f = fake_rpc(vec![Act::Ok]);
        let signer = PrivateKeySigner::random();
        let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
            .await
            .unwrap();
        assert_same_raw(&f, &hash, 1);
    }

    // 잔액 0 계정의 실제 RPC 호출에서 USDC revert 와 ETH 가스 부족 모두 확실한 실패로 판정된다.
    #[tokio::test]
    #[ignore = "네트워크 필요 — Base Sepolia RPC (잔액 0 키, 돈 안 듦)"]
    async fn broadcast_from_an_empty_key_is_a_definite_failure() {
        use crate::chain::BASE_SEPOLIA;
        let signer = PrivateKeySigner::random();
        let to = Address::from([0x11u8; 20]);
        with_pinned_chain(BASE_SEPOLIA.chain_id, async {
            // USDC 0.01: 가스 추정 단계 revert.
            let tx = TransactionRequest::default()
                .with_to(BASE_SEPOLIA.usdc_address)
                .with_input(
                    IERC20::transferCall {
                        to,
                        amount: U256::from(10_000u64),
                    }
                    .abi_encode(),
                );
            match broadcast(&signer, tx, &Journal::unrecorded("USDC")).await {
                Err(SendError::Failed(m)) => println!("① Failed: {m}"),
                other => panic!("① 확실한 실패여야 한다: {other:?}"),
            }
            // 0 ETH 네이티브: 서명·제출 단계 가스 부족 거절.
            let tx = TransactionRequest::default()
                .with_to(to)
                .with_value(U256::ZERO);
            match broadcast(&signer, tx, &Journal::unrecorded("ETH")).await {
                Err(SendError::Failed(m)) => println!("② Failed: {m}"),
                other => panic!("② 확실한 실패여야 한다: {other:?}"),
            }
        })
        .await;
    }

    // 가스 부족 안내 문구에 ETH 가 포함된다.
    #[test]
    fn insufficient_gas_names_the_gas_token() {
        let raw = "insufficient funds for gas * price + value: have 0 want 1";
        let base = humanize_chain_error(raw, "USDC");
        assert!(base.contains("ETH"), "{base}");
    }

    // 불명 안내 문구에 tx 해시와 재전송 주의 문구가 포함된다.
    #[test]
    fn unknown_message_carries_hash_and_warning() {
        let m = unknown_send_message("0xabc", "제출 응답 시간 초과");
        assert!(m.contains("0xabc") && m.contains("다시 보내기 전에"), "{m}");
    }

    // ManualSendError 직렬화 형식이 unknownHash 유무로 불명과 실패를 구분한다.
    #[test]
    fn manual_send_error_shape_splits_unknown_from_failed() {
        let unknown = ManualSendError::from(SendError::Unknown {
            hash: "0xabc".into(),
            msg: "m".into(),
        });
        assert_eq!(
            serde_json::to_value(&unknown).unwrap(),
            serde_json::json!({ "msg": "m", "unknownHash": "0xabc" })
        );
        let failed = ManualSendError::from(SendError::Failed("f".into()));
        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            serde_json::json!({ "msg": "f", "unknownHash": null })
        );
        let early = ManualSendError::from("잠김".to_string());
        assert_eq!(serde_json::to_value(&early).unwrap()["unknownHash"], serde_json::Value::Null);
    }

    // USDC 6 decimals 금액 파싱을 검증한다.
    #[test]
    fn usdc_amount_parses_with_6_decimals() {
        let v: U256 = parse_usdc_nonneg("1.5", 6).unwrap();
        assert_eq!(v, U256::from(1_500_000u64));
    }

    // 체인 에러 문구 매핑과 토큰 문맥 구분, hex data 제거를 검증한다.
    #[test]
    fn humanize_maps_common_chain_errors() {
        let raw = "server returned an error response: error code 3: execution reverted: \
                   ERC20: transfer amount exceeds balance, data: \"0x08c379a0...\"";
        assert_eq!(
            humanize_chain_error(raw, "USDC"),
            "USDC 잔액이 부족해요. 충전 후 다시 시도하세요."
        );
        assert!(
            humanize_chain_error("insufficient funds for gas * price + value", "ETH")
                .starts_with("ETH가 부족해요")
        );
        assert_eq!(
            humanize_chain_error("transaction cost exceeds balance", "ETH"),
            "ETH 잔액이 부족해요. 충전 후 다시 시도하세요."
        );
        let other = "execution reverted: Pausable: paused, data: \"0xdeadbeef\"";
        assert_eq!(
            humanize_chain_error(other, "USDC"),
            "전송이 거부됐어요: Pausable: paused"
        );
        assert_eq!(
            humanize_chain_error("server returned an error response: nonce too low", "ETH"),
            "전송에 실패했어요: nonce too low"
        );
    }

    // 실제 Base Sepolia 공개 RPC 잔액 조회(네트워크 필요).
    #[tokio::test]
    #[ignore = "네트워크 필요 (Base Sepolia 공개 RPC)"]
    async fn live_balance_query() {
        let b = get_balances("0x8b7ba5077d261739f5FeBB31B10167671e590161".into())
            .await
            .expect("잔액 조회 성공");
        println!("ETH = {}  USDC = {}", b.eth, b.usdc);
        assert!(b.eth.parse::<f64>().is_ok());
        assert!(b.usdc.parse::<f64>().is_ok());
    }
}
