// 온체인 송금 및 잔액 조회 — 잔액 조회·주소 파싱·체인 오류 정리와 수동 송금 상태 가드를 담당한다.
// 서명자를 받는 `do_send_*` 코어와 비밀번호 래퍼를 분리해 수동 송금·AI 승인 경로가 공유한다(자율 승인은 USDC만 사용).
// 긴급 잠금·단일/일일 한도·내역·누적 기록은 모두 코어에서 일괄 적용한다.

mod broadcast;
mod send;
#[cfg(test)]
mod tests;

pub(crate) use broadcast::{broadcast, settle_broadcast, Journal, SendError};
pub(crate) use send::*;

use crate::chain::{active_chain, IERC20};
use crate::i18n::{tf, ts};
use crate::settings::{effective_rpc, redact_urls};
use crate::wallet::active_account_index;
use alloy::primitives::{
    utils::{format_ether, format_units},
    Address, U256,
};
use alloy::providers::{Provider, ProviderBuilder};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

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
