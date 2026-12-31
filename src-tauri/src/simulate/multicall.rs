// 여러 읽기 호출을 Multicall3 `aggregate3` 하나로 묶는다.
// 주소의 런타임 바이트코드가 공식 배포본과 같을 때만 결과를 믿고, 어긋나면 개별 호출로 넘어가지 않고 막는다.
use super::rpc::{bytes, check_seal, connect_cached, request, TIMEOUT, TOTAL_WAIT};
use super::{validate_chain, SimError};
use crate::chain::ChainConfig;
use crate::rpc_pool;
use alloy::primitives::{address, b256, keccak256, Address, B256, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::sol_types::SolCall;
use serde_json::json;

pub(crate) const MULTICALL3_ADDRESS: Address =
    address!("0xcA11bde05977b3631167028862bE2a173976CA11");
pub(crate) const MULTICALL3_CODE_LEN: usize = 3808;
pub(crate) const MULTICALL3_CODE_HASH: B256 =
    b256!("d5c15df687b16f2ff992fc8d767b4216323184a2bbc6ee2f9c398c318e770891");

alloy::sol! {
    interface IMulticall3 {
        #[derive(Debug)]
        struct Call3 {
            address target;
            bool allowFailure;
            bytes callData;
        }

        #[derive(Debug)]
        struct Result {
            bool success;
            bytes returnData;
        }

        function aggregate3(Call3[] calldata calls) external payable returns (Result[] memory returnData);
        function getChainId() external view returns (uint256 chainid);
        function getBlockNumber() external view returns (uint256 blockNumber);
        function getCurrentBlockTimestamp() external view returns (uint256 timestamp);
        function getEthBalance(address addr) external view returns (uint256 balance);
    }
}

pub(crate) use IMulticall3::{Call3, Result as CallResult};

pub(crate) fn verify_code(code: &[u8]) -> Result<(), SimError> {
    if code.len() != MULTICALL3_CODE_LEN || keccak256(code) != MULTICALL3_CODE_HASH {
        return Err(SimError::mismatch("MULTICALL_CODE"));
    }
    Ok(())
}

/// 하위 호출 하나라도 실패하면 묶음 전체가 리버트되도록 실패 허용을 끈다.
pub(crate) fn call3<C: SolCall>(target: Address, call: C) -> Call3 {
    Call3 {
        target,
        allowFailure: false,
        callData: call.abi_encode().into(),
    }
}

pub(crate) fn encode_aggregate3(calls: Vec<Call3>) -> TransactionRequest {
    TransactionRequest::default()
        .to(MULTICALL3_ADDRESS)
        .input(IMulticall3::aggregate3Call { calls }.abi_encode().into())
}

pub(crate) fn decode_aggregate3(raw: &[u8], calls: &[Call3]) -> Result<Vec<CallResult>, SimError> {
    let results = IMulticall3::aggregate3Call::abi_decode_returns_validate(raw)
        .map_err(|_| SimError::mismatch("MULTICALL_RESPONSE"))?;
    if results.len() != calls.len() {
        return Err(SimError::mismatch("MULTICALL_RESPONSE"));
    }
    if calls
        .iter()
        .zip(&results)
        .any(|(req, res)| !req.allowFailure && !res.success)
    {
        return Err(SimError::failed("MULTICALL_FAILED"));
    }
    Ok(results)
}

pub(crate) fn decode_call<C: SolCall>(res: &CallResult) -> Result<C::Return, SimError> {
    if !res.success {
        return Err(SimError::failed("MULTICALL_FAILED"));
    }
    C::abi_decode_returns_validate(&res.returnData).map_err(|_| SimError::mismatch("ABI_DECODE"))
}

pub(crate) fn decode_word(res: &CallResult) -> Result<U256, SimError> {
    if !res.success {
        return Err(SimError::failed("MULTICALL_FAILED"));
    }
    if res.returnData.len() != 32 {
        return Err(SimError::mismatch("ABI_WORD"));
    }
    Ok(U256::from_be_slice(&res.returnData))
}

/// `false` 여야 통과하는 불리언 조회(정지·차단·사용 여부)를 엄격히 읽는다.
pub(crate) fn decode_bool_false(res: &CallResult, code: &'static str) -> Result<(), SimError> {
    match decode_word(res)? {
        U256::ZERO => Ok(()),
        U256::ONE => Err(SimError::failed(code)),
        _ => Err(SimError::mismatch("ABI_BOOL")),
    }
}

/// Multicall3 가 직접 답하는 ETH 잔액 조회.
pub(crate) fn eth_balance(addr: Address) -> Call3 {
    call3(MULTICALL3_ADDRESS, IMulticall3::getEthBalanceCall { addr })
}

/// 서명과 무관한 화면 조회용 최신 블록 묶음 조회. 맨 앞에 `getChainId` 를 끼워 같은 응답 안에서 체인을 대조한다.
/// 돌려준 체인 ID 가 설정과 다르면 결과를 쓰지 말아야 하며, 이때는 확인 결과도 기억하지 않는다.
pub(crate) async fn read_multicall_latest_with_chain(
    url: &str,
    chain: ChainConfig,
    calls: Vec<Call3>,
) -> Result<(u64, Vec<CallResult>), SimError> {
    validate_chain(chain)?;
    let policy_epoch = crate::finance::FINANCE_GATE.policy_epoch();
    check_seal(policy_epoch)?;
    let mut full = Vec::with_capacity(calls.len() + 1);
    full.push(call3(MULTICALL3_ADDRESS, IMulticall3::getChainIdCall {}));
    full.extend(calls);
    let cached = rpc_pool::is_multicall_verified(url, chain.chain_id, policy_epoch);
    let read = tokio::time::timeout(TOTAL_WAIT, async {
        let provider =
            connect_cached(url, policy_epoch).map_err(|_| SimError::unavailable("RPC_CONNECT"))?;
        let tx = json!([encode_aggregate3(full.clone()), "latest"]);
        let call = request(&provider, url, policy_epoch, "eth_call", tx);
        let raw = if cached {
            call.await?
        } else {
            let code = json!([MULTICALL3_ADDRESS, "latest"]);
            let code = request(&provider, url, policy_epoch, "eth_getCode", code);
            let (code, raw) = tokio::join!(code, call);
            verify_code(&bytes(code?)?)?;
            raw?
        };
        let results = decode_aggregate3(&bytes(raw)?, &full)?;
        let got = decode_call::<IMulticall3::getChainIdCall>(&results[0])?;
        Ok((u64::try_from(got).unwrap_or(u64::MAX), results))
    })
    .await;
    let (got, mut results) = match read.unwrap_or(Err(TIMEOUT)) {
        Ok(read) => read,
        Err(e) => {
            // 확인해 둔 주소가 깨진 응답·리버트·시간 초과를 내면 커넥션과 확인 결과를 함께 버린다.
            if cached
                && matches!(
                    e.code,
                    "MULTICALL_CODE"
                        | "MULTICALL_RESPONSE"
                        | "MULTICALL_FAILED"
                        | "ABI_DECODE"
                        | "EXECUTION_FAILED"
                        | "RPC_RESPONSE"
                        | "TIMEOUT"
                )
            {
                rpc_pool::invalidate_url(url, policy_epoch);
            }
            return Err(e);
        }
    };
    if got == chain.chain_id {
        rpc_pool::mark_multicall_verified(url, chain.chain_id, policy_epoch);
    } else if cached {
        rpc_pool::invalidate_url(url, policy_epoch);
    }
    check_seal(policy_epoch)?;
    results.remove(0);
    Ok((got, results))
}

pub(crate) async fn read_multicall_latest(
    url: &str,
    chain: ChainConfig,
    calls: Vec<Call3>,
) -> Result<Vec<CallResult>, SimError> {
    match read_multicall_latest_with_chain(url, chain, calls).await? {
        (got, results) if got == chain.chain_id => Ok(results),
        _ => Err(SimError::failed("CHAIN_ID")),
    }
}
