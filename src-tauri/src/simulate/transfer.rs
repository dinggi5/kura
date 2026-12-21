use super::{
    eval, fees, local,
    rpc::{pinned, Rpc, Snapshot},
    validate_payment, SimError, SimulationPreview,
};
use crate::chain::{ChainConfig, IERC20};
use crate::transfer::prepare::{self, Asset, Intent};
use alloy::primitives::{Address, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;

alloy::sol! {
    function paused() external view returns (bool);
    function isBlacklisted(address account) external view returns (bool);
}

pub(super) async fn require_false(
    at: &Snapshot,
    contract: Address,
    data: Vec<u8>,
    code: &'static str,
) -> Result<(), SimError> {
    match at.word(contract, data).await? {
        U256::ZERO => Ok(()),
        U256::ONE => Err(SimError::failed(code)),
        _ => Err(SimError::mismatch("ABI_BOOL")),
    }
}

pub(super) async fn usdc_state(
    at: &Snapshot,
    chain: ChainConfig,
    intent: Intent,
) -> Result<(U256, U256), SimError> {
    let usdc = chain.usdc_address;
    if !at.has_code(usdc).await? {
        return Err(SimError::failed("USDC_CODE"));
    }
    let blacklist = |account| {
        require_false(
            at,
            usdc,
            isBlacklistedCall { account }.abi_encode(),
            "BLACKLISTED",
        )
    };
    let balance = |owner| at.word(usdc, IERC20::balanceOfCall { owner }.abi_encode());
    let (_, _, _, sender, recipient) = tokio::try_join!(
        require_false(at, usdc, pausedCall {}.abi_encode(), "PAUSED"),
        blacklist(intent.from),
        blacklist(intent.to),
        balance(intent.from),
        balance(intent.to),
    )?;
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
    if asset == Asset::Usdc && result.as_ref() != U256::ONE.to_be_bytes::<32>() {
        return Err(SimError::failed("USDC_TRANSFER"));
    }
    Ok(())
}

pub(crate) struct CheckedTransfer {
    preview: SimulationPreview,
    pub(crate) fee_ceiling: U256,
    pub(crate) intent: Intent,
    tx: TransactionRequest,
    provider: Rpc,
}

// 검증이 끝난 거래만 서명 함수로 넘긴다. 외부에서 요청을 바꾸거나 다시 서명할 수 없다.
impl CheckedTransfer {
    pub(crate) fn into_parts(self) -> (TransactionRequest, Rpc) {
        (self.tx, self.provider)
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
        let eth = at.balance(intent.from).await?;
        let (sender, recipient) = match intent.asset {
            Asset::Eth => {
                let (recipient, has_code) =
                    tokio::try_join!(at.balance(intent.to), at.has_code(intent.to))?;
                if has_code {
                    // 호출이 성공해도 수취 컨트랙트가 ETH를 다시 보낼 수 있다.
                    check_call(&at, &intent.request(chain), Asset::Eth).await?;
                    return Err(SimError::unavailable("CONTRACT_RECIPIENT"));
                }
                (eth, recipient)
            }
            Asset::Usdc => usdc_state(&at, chain, intent).await?,
        };
        let (tx, estimate) = prepare::unsigned(&at, chain, intent, gas_limit_override).await?;
        let ((), fees) = tokio::try_join!(
            check_call(&at, &tx, intent.asset),
            fees::quote(&at, &tx, estimate)
        )?;
        match intent.asset {
            Asset::Eth => {
                local::eth_transfer(&at, chain, intent.from, intent.to, intent.amount).await?
            }
            Asset::Usdc => {
                let payment = (intent.from, intent.to, intent.amount);
                local::usdc_transfer(&at, chain, payment, (sender, recipient)).await?;
            }
        }
        let changes = match intent.asset {
            Asset::Eth => eval::eth(sender, recipient, intent.amount, fees)?,
            Asset::Usdc => eval::usdc(sender, recipient, intent.amount, Some((eth, fees)))?,
        };
        Ok(CheckedTransfer {
            fee_ceiling: fees.ceiling,
            intent,
            preview: SimulationPreview::success(&at.head, changes, Some(fees)),
            tx,
            provider: at.provider,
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
