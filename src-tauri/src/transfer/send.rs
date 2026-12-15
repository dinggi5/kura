// ETH·USDC 온체인 송금 커맨드와 서명자 기반 송금 코어(잠금·한도·내역 일괄 적용).

use super::{
    broadcast, ensure_seen_target, parse_to_addr, settle_broadcast, Journal, ManualSend,
    ManualSendError, SendError,
};
use crate::chain::{active_chain, with_pinned_chain, IERC20};
use crate::history::log_attempt;
use crate::i18n::ts;
use crate::limits::{
    parse_eth_nonneg, parse_limit_eth, parse_limit_usdc, parse_usdc_nonneg, reserve_spend,
};
use crate::lock::read_lock;
use crate::settings::read_settings;
use crate::trusted::record_trusted;
use crate::wallet::{active_account_index, unlock_signer, with_pinned_account};
use alloy::network::TransactionBuilder;
use alloy::primitives::U256;
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use alloy::sol_types::SolCall;
use zeroize::Zeroizing;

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
    let chain = active_chain();
    let limits = read_settings().limits_for(chain.chain_id);
    let single = parse_limit_eth(&limits.single_eth, chain.testnet)?;
    let daily = parse_limit_eth(&limits.daily_eth, chain.testnet)?;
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
    let chain = active_chain();
    let limits = read_settings().limits_for(chain.chain_id);
    let single: U256 = parse_limit_usdc(&limits.single_usdc, dec, chain.testnet)?;
    let daily: U256 = parse_limit_usdc(&limits.daily_usdc, dec, chain.testnet)?;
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
