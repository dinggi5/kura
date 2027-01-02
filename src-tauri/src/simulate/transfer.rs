use super::{
    erc20, eval, fees,
    multicall::{call3, decode_bool_false, decode_word, eth_balance, Call3, CallResult},
    rpc::{pinned, Rpc, Snapshot},
    validate_payment, SimError, SimulationPreview,
};
use crate::chain::{ChainConfig, IERC20};
use crate::transfer::prepare::{self, Asset, Intent};
use alloy::primitives::{Address, U256};
use alloy::rpc::types::TransactionRequest;

alloy::sol! {
    function paused() external view returns (bool);
    function isBlacklisted(address account) external view returns (bool);
}

/// `[paused, isBlacklisted(from), isBlacklisted(to), balanceOf(from), balanceOf(to)]` 순서로 묶는다.
pub(crate) fn usdc_state_calls(chain: ChainConfig, intent: Intent) -> Vec<Call3> {
    let usdc = chain.usdc_address;
    vec![
        call3(usdc, pausedCall {}),
        call3(
            usdc,
            isBlacklistedCall {
                account: intent.from,
            },
        ),
        call3(usdc, isBlacklistedCall { account: intent.to }),
        call3(usdc, IERC20::balanceOfCall { owner: intent.from }),
        call3(usdc, IERC20::balanceOfCall { owner: intent.to }),
    ]
}

pub(crate) async fn decode_usdc_state(
    at: &Snapshot,
    usdc: Address,
    intent: Intent,
    slice: &[CallResult],
) -> Result<(U256, U256), SimError> {
    let [paused, from_bl, to_bl, sender, recipient] = slice else {
        return Err(SimError::mismatch("MULTICALL_RESPONSE"));
    };
    // 코드 없는 주소 호출도 빈 응답으로 성공하므로 이때만 코드 유무를 따로 확인해 원인을 구분한다.
    if paused.success && paused.returnData.is_empty() && !at.has_code(usdc).await? {
        return Err(SimError::failed("USDC_CODE"));
    }
    decode_bool_false(paused, "PAUSED")?;
    decode_bool_false(from_bl, "BLACKLISTED")?;
    decode_bool_false(to_bl, "BLACKLISTED")?;
    let (sender, recipient) = (decode_word(sender)?, decode_word(recipient)?);
    if sender < intent.amount {
        return Err(SimError::failed("USDC_BALANCE"));
    }
    Ok((sender, recipient))
}

pub(super) async fn check_call(
    at: &Snapshot,
    tx: &TransactionRequest,
    asset: Asset,
) -> Result<(), SimError> {
    let result = at.call(tx).await?;
    match asset {
        Asset::Usdc if result.as_ref() != U256::ONE.to_be_bytes::<32>() => {
            Err(SimError::failed("USDC_TRANSFER"))
        }
        Asset::Erc20 { .. } if !erc20::transfer_succeeded(&result) => {
            Err(SimError::failed("TOKEN_TRANSFER"))
        }
        _ => Ok(()),
    }
}

pub(crate) struct CheckedTransfer {
    preview: SimulationPreview,
    pub(crate) fee_ceiling: U256,
    pub(crate) intent: Intent,
    pub(crate) chain: ChainConfig,
    pub(crate) onchain_symbol: Option<String>,
    tx: TransactionRequest,
    provider: Rpc,
    url: String,
    policy_epoch: u64,
}

// 검증이 끝난 거래만 서명 함수로 넘긴다. 외부에서 요청을 바꾸거나 다시 서명할 수 없다.
impl CheckedTransfer {
    pub(crate) fn into_parts(self) -> (TransactionRequest, Rpc, String, u64) {
        (self.tx, self.provider, self.url, self.policy_epoch)
    }

    pub(super) fn into_preview(self) -> SimulationPreview {
        self.preview
    }
}

// 미리보기와 제출 모두 동일한 검증을 실행한다. 제출 시에는 이 호출의 결과만 서명한다.
pub(crate) async fn checked_transfer(
    url: &str,
    chain: ChainConfig,
    intent: Intent,
    gas_limit_override: Option<u64>,
) -> Result<CheckedTransfer, SimError> {
    validate_payment(intent.from, intent.to, intent.amount)?;
    pinned(url, chain, |at| async move {
        let (eth, sender, recipient, onchain_symbol) = match intent.asset {
            Asset::Eth => {
                let (balances, has_code) = tokio::join!(
                    at.aggregate3(vec![eth_balance(intent.from), eth_balance(intent.to)]),
                    at.has_code(intent.to),
                );
                let balances = balances?;
                let (eth, recipient) = (decode_word(&balances[0])?, decode_word(&balances[1])?);
                if has_code? {
                    // 호출이 성공해도 수취 컨트랙트가 ETH를 다시 보낼 수 있다.
                    // ERC-8021 접미사는 EOA ETH 송금에만 붙이므로 컨트랙트 사전 판별은 순수 ETH 호출로 확인한다.
                    check_call(&at, &intent.plain_request(chain), Asset::Eth).await?;
                    return Err(SimError::unavailable("CONTRACT_RECIPIENT"));
                }
                (eth, eth, recipient, None)
            }
            Asset::Usdc => {
                let mut calls = vec![eth_balance(intent.from)];
                calls.extend(usdc_state_calls(chain, intent));
                let res = at.aggregate3(calls).await?;
                let eth = decode_word(&res[0])?;
                let (sender, recipient) =
                    decode_usdc_state(&at, chain.usdc_address, intent, &res[1..]).await?;
                (eth, sender, recipient, None)
            }
            Asset::Erc20 { contract, decimals } => {
                let state = erc20::read_state(&at, chain, contract, decimals, intent).await?;
                (state.eth, state.sender, state.recipient, Some(state.symbol))
            }
        };
        let (tx, estimate) = prepare::unsigned(&at, chain, intent, gas_limit_override).await?;
        let ((), fees) = tokio::try_join!(
            check_call(&at, &tx, intent.asset),
            fees::quote(&at, &tx, estimate)
        )?;
        let changes = match intent.asset {
            Asset::Eth => eval::eth(sender, recipient, intent.amount, fees)?,
            Asset::Usdc => eval::usdc(sender, recipient, intent.amount, Some((eth, fees)))?,
            Asset::Erc20 { contract, decimals } => {
                let token = (contract.to_string(), decimals);
                eval::erc20(token, sender, recipient, intent.amount, (eth, fees))?
            }
        };
        Ok(CheckedTransfer {
            fee_ceiling: fees.ceiling,
            intent,
            chain,
            onchain_symbol,
            preview: SimulationPreview::success(&at.head, changes, Some(fees)),
            tx,
            provider: at.provider,
            url: at.url,
            policy_epoch: at.policy_epoch,
        })
    })
    .await
}

pub(crate) async fn simulate_eth_transfer(
    rpc_url: &str,
    chain: ChainConfig,
    from: Address,
    to: Address,
    value: U256,
    gas_limit_override: Option<u64>,
) -> Result<SimulationPreview, SimError> {
    let intent = Intent {
        asset: Asset::Eth,
        from,
        to,
        amount: value,
    };
    Ok(checked_transfer(rpc_url, chain, intent, gas_limit_override)
        .await?
        .preview)
}

pub(crate) async fn simulate_usdc_transfer(
    rpc_url: &str,
    chain: ChainConfig,
    from: Address,
    to: Address,
    amount: U256,
    gas_limit_override: Option<u64>,
) -> Result<SimulationPreview, SimError> {
    let intent = Intent {
        asset: Asset::Usdc,
        from,
        to,
        amount,
    };
    Ok(checked_transfer(rpc_url, chain, intent, gas_limit_override)
        .await?
        .preview)
}
