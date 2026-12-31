use super::{rpc::Snapshot, SimError};
use alloy::consensus::SignableTransaction;
use alloy::primitives::{address, Address, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;

const ORACLE: Address = address!("420000000000000000000000000000000000000F");
const L1_ERROR: SimError = SimError::unavailable("L1_FEE");

alloy::sol! {
    function getL1Fee(bytes unsignedTx) external view returns (uint256);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fees {
    pub gas_estimate: u64,
    pub estimated: U256,
    pub ceiling: U256,
}

pub(crate) fn prices(base: U256, priority: U256) -> Result<(u128, u128), SimError> {
    let cap = base
        .checked_mul(U256::from(2))
        .and_then(|v| v.checked_add(priority))
        .ok_or(SimError::OVERFLOW)?;
    Ok((
        cap.try_into().map_err(|_| SimError::OVERFLOW)?,
        priority.try_into().map_err(|_| SimError::OVERFLOW)?,
    ))
}

async fn l1_fee(at: &Snapshot, unsigned: Vec<u8>) -> Result<U256, SimError> {
    let data = getL1FeeCall {
        unsignedTx: unsigned.into(),
    }
    .abi_encode();
    let (has_code, word) = tokio::join!(at.has_code(ORACLE), at.word(ORACLE, data));
    if !has_code? {
        #[cfg(test)]
        if at.local_mock {
            return Ok(U256::ZERO);
        }
        return Err(L1_ERROR);
    }
    word.map_err(|e| match e.code {
        "STALE_BLOCK" | "TIMEOUT" => e,
        _ => L1_ERROR,
    })
}

// L1 비용은 해당 블록의 견적이다. L2는 서명할 gas limit과 단가 상한을 그대로 쓴다.
pub(crate) async fn quote(
    at: &Snapshot,
    request: &TransactionRequest,
    estimate: u64,
) -> Result<Fees, SimError> {
    let tx = request
        .clone()
        .build_1559()
        .map_err(|_| SimError::INVALID_TX)?;
    let l1 = l1_fee(at, tx.encoded_for_signing()).await?;
    let max = U256::from(tx.max_fee_per_gas);
    let price = at
        .head
        .base_fee_per_gas
        .checked_add(U256::from(tx.max_priority_fee_per_gas))
        .ok_or(SimError::OVERFLOW)?
        .min(max);
    let total = |gas: u64, rate: U256| {
        U256::from(gas)
            .checked_mul(rate)
            .and_then(|v| v.checked_add(l1))
            .ok_or(SimError::OVERFLOW)
    };
    Ok(Fees {
        gas_estimate: estimate,
        estimated: total(estimate, price)?,
        ceiling: total(tx.gas_limit, max)?,
    })
}
