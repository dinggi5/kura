// 상태 조회는 반드시 Snapshot을 거친다. pending nonce만 제출 대기 거래를 반영한다.
#[cfg(test)]
pub(crate) use super::tests::Rpc;
#[cfg(test)]
pub(super) use super::tests::connect as connect_cached;
use super::multicall::{
    decode_aggregate3, encode_aggregate3, verify_code, Call3, CallResult, MULTICALL3_ADDRESS,
};
use super::{validate_chain, SimError};
use crate::chain::ChainConfig;
use crate::rpc_pool;
#[cfg(not(test))]
pub(super) use crate::rpc_pool::provider as connect_cached;
use alloy::primitives::{Address, Bytes, B256, U256};
use alloy::providers::transport::RpcError;
#[cfg(not(test))]
use alloy::providers::Provider;
#[cfg(not(test))]
pub(crate) use alloy::providers::RootProvider as Rpc;
use alloy::rpc::types::TransactionRequest;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::{future::Future, time::Duration};
use tokio::time::timeout;

const CALL_WAIT: Duration = Duration::from_secs(5);
pub(super) const TOTAL_WAIT: Duration = Duration::from_secs(12);
pub(super) const TIMEOUT: SimError = SimError::unavailable("TIMEOUT");
const MALFORMED: SimError = SimError::unavailable("RPC_RESPONSE");
const STALE: SimError = SimError::unavailable("STALE_BLOCK");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlockHead {
    pub number: u64,
    pub hash: B256,
    pub timestamp: u64,
    pub base_fee_per_gas: U256,
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) provider: Rpc,
    pub head: BlockHead,
    pub(crate) policy_epoch: u64,
    pub(crate) url: String,
    multicall_verified: Arc<AtomicBool>,
    #[cfg(test)]
    pub local_mock: bool,
}

/// 제출 중 치명 전송 오류·시간 초과가 나면 고착 커넥션을 버리고 새 연결로 갈아탄다.
pub(crate) fn reset_submit_provider(provider: &mut Rpc, url: &str, policy_epoch: u64) {
    rpc_pool::invalidate_url(url, policy_epoch);
    if let Ok(fresh) = connect_cached(url, policy_epoch) {
        *provider = fresh;
    }
}

pub(super) fn check_seal(policy_epoch: u64) -> Result<(), SimError> {
    if crate::finance::FINANCE_GATE.seal_blocked()
        || crate::finance::FINANCE_GATE.policy_epoch() != policy_epoch
    {
        return Err(SimError::unavailable(crate::seal::gate::BLOCKED));
    }
    Ok(())
}

fn quantity(v: &Value) -> Result<U256, SimError> {
    let s = v
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .ok_or(MALFORMED)?;
    if s.is_empty() || s.len() > 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(MALFORMED);
    }
    U256::from_str_radix(s, 16).map_err(|_| MALFORMED)
}

fn number(v: &Value) -> Result<u64, SimError> {
    quantity(v)?.try_into().map_err(|_| MALFORMED)
}

pub(super) fn bytes(v: Value) -> Result<Bytes, SimError> {
    let s = v
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .ok_or(MALFORMED)?;
    if !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(MALFORMED);
    }
    alloy::hex::decode(s).map(Into::into).map_err(|_| MALFORMED)
}

fn is_rate_limited(e: &alloy::providers::transport::TransportError) -> bool {
    match e {
        RpcError::Transport(t) => {
            let s = t.to_string().to_ascii_lowercase();
            s.contains("429") || s.contains("too many requests") || s.contains("rate limit")
        }
        RpcError::ErrorResp(p) => {
            let msg = p.message.to_ascii_lowercase();
            p.code == 429 || msg.contains("rate limit") || msg.contains("too many requests")
        }
        _ => false,
    }
}

// 시간 초과·끊김 같은 전송 오류는 커넥션을 버리고, 속도 제한과 JSON-RPC 오류는 유지한다.
async fn raw_with_retry(
    provider: &Rpc,
    url: &str,
    policy_epoch: u64,
    method: &'static str,
    params: Value,
) -> Result<Result<Value, alloy::providers::transport::TransportError>, SimError> {
    for wait_ms in [Some(250u64), Some(650), None] {
        check_seal(policy_epoch)?;
        let res = timeout(CALL_WAIT, provider.raw_request(method.into(), params.clone()))
            .await
            .map_err(|_| {
                rpc_pool::invalidate_url(url, policy_epoch);
                TIMEOUT
            })?;
        if matches!(&res, Err(e) if rpc_pool::is_fatal_transport_error(e)) {
            rpc_pool::invalidate_url(url, policy_epoch);
        }
        match (res, wait_ms) {
            (Err(ref e), Some(ms)) if is_rate_limited(e) => {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            (other, _) => return Ok(other),
        }
    }
    unreachable!()
}

pub(super) async fn request(
    provider: &Rpc,
    url: &str,
    policy_epoch: u64,
    method: &'static str,
    params: Value,
) -> Result<Value, SimError> {
    raw_with_retry(provider, url, policy_epoch, method, params)
        .await?
        .map_err(request_error)
}

fn request_error(e: alloy::providers::transport::TransportError) -> SimError {
    if let RpcError::ErrorResp(p) = e {
        let msg = p.message.to_ascii_lowercase();
        if p.code == 3 || msg.contains("execution reverted") || msg.contains("insufficient funds") {
            return SimError::failed("EXECUTION_FAILED");
        }
        if msg.contains("header not found")
            || msg.contains("missing trie node")
            || msg.contains("block not found")
        {
            return STALE;
        }
    }
    SimError::unavailable("RPC_ERROR")
}

// 노드마다 리버트 데이터를 문자열 또는 `{ data }` 객체로 싣는다.
fn revert_data(raw: Option<&str>) -> Bytes {
    let Some(value) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else {
        return Bytes::new();
    };
    let hex = match &value {
        Value::String(_) => value,
        Value::Object(map) => map.get("data").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    bytes(hex).unwrap_or_default()
}

async fn block(
    provider: &Rpc,
    url: &str,
    policy_epoch: u64,
    tag: &str,
) -> Result<BlockHead, SimError> {
    // Base 예치 트랜잭션을 역직렬화하지 않는다.
    let v = request(
        provider,
        url,
        policy_epoch,
        "eth_getBlockByNumber",
        json!([tag, false]),
    )
    .await?;
    if v.is_null() {
        return Err(STALE);
    }
    let hash = B256::try_from(bytes(v["hash"].clone())?.as_ref()).map_err(|_| MALFORMED)?;
    if hash.is_zero() {
        return Err(MALFORMED);
    }
    let timestamp = number(&v["timestamp"]).map_err(|_| STALE)?;
    if timestamp.abs_diff(crate::store::now_secs()) > 120 {
        return Err(STALE);
    }
    Ok(BlockHead {
        number: number(&v["number"])?,
        hash,
        timestamp,
        base_fee_per_gas: quantity(&v["baseFeePerGas"])?,
    })
}

pub(crate) async fn pinned<T, F: Future<Output = Result<T, SimError>>>(
    url: &str,
    chain: ChainConfig,
    run: impl Fn(Snapshot) -> F,
) -> Result<T, SimError> {
    validate_chain(chain)?;
    let policy_epoch = crate::finance::FINANCE_GATE.policy_epoch();
    check_seal(policy_epoch)?;
    timeout(TOTAL_WAIT, async {
        check_seal(policy_epoch)?;
        let provider = connect_cached(url, policy_epoch)
            .map_err(|_| SimError::unavailable("RPC_CONNECT"))?;
        for _ in 0..2 {
            if number(&request(&provider, url, policy_epoch, "eth_chainId", json!([])).await?)?
                != chain.chain_id
            {
                return Err(SimError::failed("CHAIN_ID"));
            }
            let head = match block(&provider, url, policy_epoch, "latest").await {
                Err(STALE) => continue,
                other => other?,
            };
            let snapshot = Snapshot {
                provider: provider.clone(),
                head,
                policy_epoch,
                url: url.to_string(),
                multicall_verified: Arc::new(AtomicBool::new(false)),
                #[cfg(test)]
                local_mock: url.starts_with("mock://")
                    || url
                        .strip_prefix("http://")
                        .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
                        .is_some_and(|a| a.ip().is_loopback()),
            };
            let result = run(snapshot).await;
            if matches!(result, Err(STALE)) {
                continue;
            }
            if matches!(&result, Err(e) if e.status == super::SimulationStatus::Unavailable) {
                return result;
            }
            match block(&provider, url, policy_epoch, &format!("{:#x}", head.number)).await {
                Ok(check) if head == check => return result,
                Ok(_) | Err(STALE) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(STALE)
    })
    .await
    .map_err(|_| TIMEOUT)?
}

impl Snapshot {
    async fn state(
        &self,
        method: &'static str,
        arg: impl serde::Serialize,
    ) -> Result<Value, SimError> {
        request(
            &self.provider,
            &self.url,
            self.policy_epoch,
            method,
            json!([arg, format!("{:#x}", self.head.number)]),
        )
        .await
    }

    pub(crate) async fn code(&self, address: Address) -> Result<Bytes, SimError> {
        bytes(self.state("eth_getCode", address).await?)
    }

    pub(crate) async fn has_code(&self, address: Address) -> Result<bool, SimError> {
        Ok(!self.code(address).await?.is_empty())
    }

    pub(crate) async fn call(&self, tx: &TransactionRequest) -> Result<Bytes, SimError> {
        bytes(self.state("eth_call", tx).await?)
    }

    /// 고정 블록에서 묶음 조회한다. 스냅샷마다 첫 묶음은 바이트코드 확인을 같은 왕복에 함께 보낸다.
    pub(crate) async fn aggregate3(&self, calls: Vec<Call3>) -> Result<Vec<CallResult>, SimError> {
        let tx = encode_aggregate3(calls.clone());
        let raw = if self.multicall_verified.load(Ordering::Acquire) {
            self.call(&tx).await?
        } else {
            let (code, raw) = tokio::join!(self.code(MULTICALL3_ADDRESS), self.call(&tx));
            verify_code(&code?)?;
            self.multicall_verified.store(true, Ordering::Release);
            raw?
        };
        decode_aggregate3(&raw, &calls)
    }

    /// 리버트를 `Ok(Err(data))`로 돌려 호출자가 커스텀 오류를 해석하게 한다.
    /// 리버트 데이터를 읽지 못하면 빈 바이트로 돌려 일반 실패로 처리하게 한다.
    pub(crate) async fn call_or_revert(
        &self,
        tx: &TransactionRequest,
    ) -> Result<Result<Bytes, Bytes>, SimError> {
        let params = json!([tx, format!("{:#x}", self.head.number)]);
        let reply =
            raw_with_retry(&self.provider, &self.url, self.policy_epoch, "eth_call", params).await?;
        match reply {
            Ok(v) => bytes(v).map(Ok),
            Err(RpcError::ErrorResp(p))
                if p.code == 3
                    || p.message.to_ascii_lowercase().contains("execution reverted") =>
            {
                Ok(Err(revert_data(p.data.as_deref().map(|d| d.get()))))
            }
            Err(e) => Err(request_error(e)),
        }
    }

    pub(crate) async fn word(&self, address: Address, input: Vec<u8>) -> Result<U256, SimError> {
        let output = self
            .call(
                &TransactionRequest::default()
                    .to(address)
                    .input(input.into()),
            )
            .await?;
        if output.len() != 32 {
            return Err(SimError::mismatch("ABI_WORD"));
        }
        Ok(U256::from_be_slice(&output))
    }

    pub(crate) async fn estimate(&self, tx: &TransactionRequest) -> Result<u64, SimError> {
        number(&self.state("eth_estimateGas", tx).await?)
    }

    pub(crate) async fn nonce(&self, from: Address) -> Result<u64, SimError> {
        number(
            &request(
                &self.provider,
                &self.url,
                self.policy_epoch,
                "eth_getTransactionCount",
                json!([from, "pending"]),
            )
            .await?,
        )
    }

    pub(crate) async fn priority(&self) -> Result<U256, SimError> {
        quantity(
            &request(
                &self.provider,
                &self.url,
                self.policy_epoch,
                "eth_maxPriorityFeePerGas",
                json!([]),
            )
            .await?,
        )
    }

    /// 트랜잭션 영수증의 실행 성공 여부(`None` = 미채굴, `Some(true)` = 성공, `Some(false)` = 리버트).
    pub(crate) async fn receipt_status(&self, hash: B256) -> Result<Option<bool>, SimError> {
        let v = request(
            &self.provider,
            &self.url,
            self.policy_epoch,
            "eth_getTransactionReceipt",
            json!([hash]),
        )
        .await?;
        if v.is_null() {
            return Ok(None);
        }
        let got = B256::try_from(bytes(v["transactionHash"].clone())?.as_ref()).map_err(|_| MALFORMED)?;
        if got != hash {
            return Err(MALFORMED);
        }
        let status = quantity(&v["status"])?;
        match status {
            U256::ONE => Ok(Some(true)),
            U256::ZERO => Ok(Some(false)),
            _ => Err(MALFORMED),
        }
    }
}
