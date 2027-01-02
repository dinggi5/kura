// 등록 토큰의 상태를 고정 블록에서 읽는다. USDC 전용 검사(정지·차단 목록)는 표준에 없어 부르지 않는다.
use super::{
    multicall::{call3, decode_call, decode_word, eth_balance, Call3, CallResult},
    rpc::Snapshot,
    SimError, SimulationPreview,
};
use crate::chain::{ChainConfig, IERC20};
use crate::tokens::{check_meta, IERC20Meta, Token};
use crate::transfer::{check_contract, prepare::Intent};
use alloy::primitives::{Address, U256};

const NO_CODE: SimError = SimError::failed("TOKEN_CODE");
const BAD_DECIMALS: SimError = SimError::mismatch("TOKEN_DECIMALS");
const BAD_SYMBOL: SimError = SimError::mismatch("TOKEN_SYMBOL");

pub(super) struct TokenState {
    pub eth: U256,
    pub sender: U256,
    pub recipient: U256,
    pub symbol: String,
}

// 리버트를 네트워크 오류와 구분하려고 토큰 호출만 실패를 허용하고 결과를 직접 확인한다.
fn token_call(call: Call3) -> Call3 {
    Call3 {
        allowFailure: true,
        ..call
    }
}

fn balance(res: &CallResult) -> Result<U256, SimError> {
    decode_word(res).map_err(|_| SimError::failed("TOKEN_STATE"))
}

pub(super) async fn read_state(
    at: &Snapshot,
    chain: ChainConfig,
    contract: Address,
    decimals: u8,
    intent: Intent,
) -> Result<TokenState, SimError> {
    check_contract(chain, contract, intent.from, intent.to)?;
    let balance_of = |owner| token_call(call3(contract, IERC20::balanceOfCall { owner }));
    let (read, has_code) = tokio::join!(
        at.aggregate3(vec![
            eth_balance(intent.from),
            token_call(call3(contract, IERC20Meta::decimalsCall {})),
            token_call(call3(contract, IERC20Meta::symbolCall {})),
            balance_of(intent.from),
            balance_of(intent.to),
        ]),
        at.has_code(contract),
    );
    let read = read?;
    // 코드 없는 주소는 어떤 호출도 빈 응답으로 성공하므로 가장 먼저 거른다.
    if !has_code? {
        return Err(NO_CODE);
    }
    let [eth, onchain, onchain_symbol, sender, recipient] = read.as_slice() else {
        return Err(SimError::mismatch("MULTICALL_RESPONSE"));
    };
    // 등록한 뒤 자릿수나 기호가 바뀌면 화면에서 본 자산·금액과 실제로 나가는 자산이 달라진다.
    if decode_word(onchain).map_err(|_| BAD_DECIMALS)? != U256::from(decimals) {
        return Err(BAD_DECIMALS);
    }
    let raw_symbol = decode_call::<IERC20Meta::symbolCall>(onchain_symbol).map_err(|_| BAD_SYMBOL)?;
    let checked = check_meta(&contract.to_string(), &raw_symbol, decimals).map_err(|_| BAD_SYMBOL)?;
    let state = TokenState {
        eth: decode_word(eth)?,
        sender: balance(sender)?,
        recipient: balance(recipient)?,
        symbol: checked.symbol,
    };
    if state.sender < intent.amount {
        return Err(SimError::failed("TOKEN_BALANCE"));
    }
    Ok(state)
}

/// 표준대로 `true` 를 돌려주거나, 아무것도 돌려주지 않는 구형 토큰만 성공으로 본다.
/// 빈 반환은 같은 블록에서 계약 코드를 확인한 뒤에만 의미가 있다.
pub(super) fn transfer_succeeded(returned: &[u8]) -> bool {
    returned.is_empty() || returned == U256::ONE.to_be_bytes::<32>()
}

pub(super) async fn simulate_erc20_transfer(
    rpc_url: &str,
    chain: ChainConfig,
    from: Address,
    token: &Token,
    to: &str,
    amount: &str,
) -> Result<SimulationPreview, SimError> {
    let intent = Intent::erc20(chain, from, token, to, amount)?;
    let checked = super::transfer::checked_transfer(rpc_url, chain, intent, None).await?;
    if checked.onchain_symbol.as_deref() != Some(token.symbol.as_str()) {
        return Err(BAD_SYMBOL);
    }
    let mut preview = checked.into_preview();
    for change in preview.changes.iter_mut().filter(|c| c.token != "ETH") {
        change.token = token.symbol.clone();
    }
    Ok(preview)
}
