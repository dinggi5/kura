// 온체인 송금 및 잔액 조회 — 잔액 조회·주소 파싱·체인 오류 정리와 수동 송금 상태 가드를 담당한다.
// 서명자를 받는 `do_send` 코어와 비밀번호 래퍼를 분리해 수동 송금·AI 승인 경로가 공유한다(자율 승인은 USDC만 사용).
// 긴급 잠금·단일/일일 한도·내역·누적 기록은 모두 코어에서 일괄 적용한다.

mod broadcast;
pub(crate) mod fault;
pub(crate) mod prepare;
mod send;
#[cfg(test)]
mod tests;

pub(crate) use broadcast::{broadcast, settle_broadcast, Journal, SendError};
pub(crate) use send::*;

use crate::chain::{active_chain, ChainConfig, IERC20};
use crate::i18n::{tf, ts};
use crate::rpc_pool::InFlight;
use crate::settings::effective_rpc;
use crate::simulate::multicall::{call3, decode_word, eth_balance, read_multicall_latest_with_chain};
use crate::simulate::SimError;
use crate::wallet::active_account_index;
use alloy::primitives::{
    utils::{format_ether, format_units},
    Address,
};
use serde::Serialize;
use std::sync::LazyLock;

/// 잔액(십진수 문자열, ETH 가스용 + USDC 결제용 + 홈에 더한 토큰).
#[derive(Clone, Serialize)]
pub(crate) struct Balances {
    eth: String,
    usdc: String,
    tokens: Vec<crate::tokens::TokenBalance>,
}

/// 체인·RPC 에러 문자열에서 흔한 원인을 사용자 안내로 매핑하고 hex data 노이즈를 제거한다.
/// `token`("USDC" | "ETH")은 일반 잔액 부족 메시지를 해당 토큰 문맥에 맞추는 데 사용한다.
pub(crate) fn humanize_chain_error(raw: &str, token: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("transfer amount exceeds balance") {
        return ts!(
            "USDC 잔액이 부족합니다. 충전 후 다시 시도하십시오.",
            "Not enough USDC. Top up and try again."
        )
        .into();
    }
    if low.contains("insufficient funds") {
        return ts!(
            "ETH가 부족합니다(가스 포함). ETH를 조금 충전한 뒤 다시 시도하십시오.",
            "Not enough ETH (gas included). Add a little ETH and try again."
        )
        .into();
    }
    // 일반 잔액 부족 메시지는 호출 토큰 문맥에 맞춰 안내한다.
    if low.contains("exceeds balance") {
        return tf!(
            "{token} 잔액이 부족합니다. 충전 후 다시 시도하십시오.",
            "Not enough {token}. Top up and try again."
        );
    }
    ts!(
        "전송이 체인에서 거부되었습니다.",
        "The chain rejected the transfer."
    )
    .into()
}

/// RPC 가 반환한 체인 ID 가 선택된 체인과 일치하는지 검증한다.
fn rpc_chain_matches(got: u64, want: u64) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    Err(tf!(
        "지정한 RPC 가 다른 체인(id {got})에 붙어 있습니다 — 고른 네트워크(id {want})와 달라서 잔액을 보여 주지 않습니다. 설정에서 RPC 를 비우거나 맞는 주소로 바꾸십시오.",
        "The custom RPC is on a different chain (id {got}) than the network you picked (id {want}), so the balance isn't shown. Clear the RPC in Settings or point it at the right chain."
    ))
}

// 같은 잔액 조회가 겹치면 한 번만 읽는다. 결과에 영향을 주는 입력은 모두 키에 넣는다.
#[derive(Clone, PartialEq, Eq, Hash)]
struct BalanceKey {
    chain_id: u64,
    rpc: String,
    policy_epoch: u64,
    addr: Address,
    tokens: Vec<(String, String, u8)>,
    #[cfg(test)]
    test_dir: Option<std::path::PathBuf>,
}

static BALANCE_READS: LazyLock<InFlight<BalanceKey, Result<Balances, String>>> =
    LazyLock::new(InFlight::new);

fn balance_error(e: SimError) -> String {
    tf!(
        "잔액을 불러오지 못했습니다({}). 네트워크와 RPC 설정을 확인하십시오.",
        "Couldn't read your balances ({}). Check the network and RPC settings.",
        e.code
    )
}

// ETH · USDC 잔액과 체인 ID 는 같은 응답에서 읽고, 더한 토큰은 따로 시간 상한을 둬 함께 기다리지 않게 한다.
async fn read_balances(
    chain: ChainConfig,
    rpc: String,
    policy_epoch: u64,
    addr: Address,
    has_tokens: bool,
) -> Result<Balances, String> {
    let calls = vec![
        eth_balance(addr),
        call3(chain.usdc_address, IERC20::balanceOfCall { owner: addr }),
    ];
    let core = async {
        let (got, res) = read_multicall_latest_with_chain(&rpc, chain, calls)
            .await
            .map_err(balance_error)?;
        rpc_chain_matches(got, chain.chain_id)?;
        let wei = decode_word(&res[0]).map_err(balance_error)?;
        let raw = decode_word(&res[1]).map_err(balance_error)?;
        Ok::<_, String>((wei, raw))
    };
    let tokens = async {
        if !has_tokens {
            return Ok::<_, String>(Vec::new());
        }
        Ok(match crate::rpc_pool::provider(&rpc, policy_epoch) {
            Ok(provider) => crate::tokens::balances_of(&provider, chain, addr).await,
            Err(_) => Vec::new(),
        })
    };
    let ((wei, raw), tokens) = tokio::try_join!(core, tokens)?;
    let eth = format_ether(wei);
    let usdc = format_units(raw, chain.usdc_decimals).map_err(|e| {
        tf!(
            "USDC 금액을 변환하지 못했습니다: {e}",
            "Couldn't convert the USDC amount: {e}"
        )
    })?;
    Ok(Balances { eth, usdc, tokens })
}

/// 활성 체인에서 ETH · USDC · 홈에 더한 토큰 잔액을 조회한다.
#[tauri::command]
pub(crate) async fn get_balances(addr_hex: String) -> Result<Balances, String> {
    let addr: Address = addr_hex
        .parse()
        .map_err(|e| tf!("주소를 읽지 못했습니다: {e}", "Couldn't read that address: {e}"))?;

    if crate::finance::FINANCE_GATE.seal_blocked() {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    let policy_epoch = crate::finance::FINANCE_GATE.policy_epoch();
    let chain = active_chain();
    let rpc = effective_rpc(chain)?;
    let check_policy = || -> Result<(), String> {
        if crate::finance::FINANCE_GATE.seal_blocked()
            || crate::finance::FINANCE_GATE.policy_epoch() != policy_epoch
        {
            return Err(crate::seal::gate::BLOCKED.into());
        }
        Ok(())
    };
    check_policy()?;
    let tokens = crate::tokens::tokens_for(chain);
    let key = BalanceKey {
        chain_id: chain.chain_id,
        rpc: rpc.clone(),
        policy_epoch,
        addr,
        tokens: tokens.iter().map(|t| (t.address.clone(), t.symbol.clone(), t.decimals)).collect(),
        #[cfg(test)]
        test_dir: crate::store::test_dir::get(),
    };
    let has_tokens = !tokens.is_empty();
    let balances = BALANCE_READS
        .run(key, || read_balances(chain, rpc, policy_epoch, addr, has_tokens))
        .await;
    // 다른 호출의 결과를 받았더라도 지금 봉인 세대에서만 보여 준다.
    check_policy()?;
    balances
}

/// 받는 주소 문자열을 파싱한다(ETH/USDC 송금·x402 서명 공용).
pub(crate) fn parse_to_addr(to: &str) -> Result<Address, String> {
    crate::policy::normalize_evm_address(to)?
        .parse()
        .map_err(|e| {
            tf!(
                "받는 주소가 올바르지 않습니다: {e}",
                "That recipient address isn't valid: {e}"
            )
        })
}

/// 보내기 화면을 연 시점의 체인·계정이 현재 활성 값과 일치하는지 검증한다(다중 창 전환 방어).
fn ensure_seen_target(chain_id: u64, account: u32) -> Result<(), String> {
    if chain_id != active_chain().chain_id {
        return Err(ts!(
            "보내기 화면을 연 뒤 네트워크가 바뀌었습니다. 아무것도 보내지 않았습니다 — 다시 열어 확인하십시오.",
            "The network changed after you opened Send. Nothing was sent — open it again and check."
        )
        .into());
    }
    if account != active_account_index() {
        return Err(ts!(
            "보내기 화면을 연 뒤 계정이 바뀌었습니다. 아무것도 보내지 않았습니다 — 다시 열어 확인하십시오.",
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
    pub(crate) msg: String,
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

pub(crate) fn is_sending() -> bool {
    crate::finance::FINANCE_GATE.is_manual_send_active()
}
