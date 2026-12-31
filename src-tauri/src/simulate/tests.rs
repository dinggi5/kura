use super::multicall::{IMulticall3 as M, MULTICALL3_ADDRESS};
use super::{authorization::*, transfer::*, *};
use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
use alloy::primitives::{B256, U256};
use alloy::sol_types::SolCall;
use alloy::providers::{
    transport::{RpcError, TransportErrorKind, TransportResult},
    Provider, RootProvider,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

pub(crate) enum Reply {
    Ok(Value),
    Error(&'static str),
    Http(u16),
    Drop,
    Broken,
    Delay(Duration, Value),
    /// `eth_call` 리버트(code 3)와 hex 리버트 데이터.
    Revert(String),
    /// 목 Multicall3 가 하위 호출을 같은 핸들러의 개별 요청으로 풀어 답한다.
    Multicall,
}

#[derive(Clone)]
pub(crate) enum Rpc {
    Node(RootProvider),
    Memory(Handler),
}

pub(super) fn connect(url: &str, policy_epoch: u64) -> TransportResult<Rpc> {
    Rpc::connect(url, policy_epoch)
}

impl Rpc {
    pub(super) fn connect(url: &str, policy_epoch: u64) -> TransportResult<Self> {
        if let Some(handler) = lookup(url) {
            return Ok(Self::Memory(handler));
        }
        crate::rpc_pool::provider(url, policy_epoch).map(Self::Node)
    }

    pub(super) async fn raw_request(
        &self,
        method: std::borrow::Cow<'static, str>,
        params: Value,
    ) -> TransportResult<Value> {
        match self {
            Self::Node(provider) => provider.raw_request(method, params).await,
            Self::Memory(handler) => respond(handler, &method, params).await,
        }
    }

    pub(crate) async fn send_raw_transaction(&self, raw: &[u8]) -> TransportResult<B256> {
        match self {
            Self::Node(provider) => Ok(*provider.send_raw_transaction(raw).await?.tx_hash()),
            Self::Memory(_) => {
                let value = self
                    .raw_request(
                        "eth_sendRawTransaction".into(),
                        json!([alloy::hex::encode_prefixed(raw)]),
                    )
                    .await?;
                serde_json::from_value(value).map_err(|e| RpcError::DeserError {
                    err: e,
                    text: String::new(),
                })
            }
        }
    }

    pub(crate) async fn get_transaction_by_hash(
        &self,
        hash: B256,
    ) -> TransportResult<Option<alloy::rpc::types::Transaction>> {
        match self {
            Self::Node(provider) => provider.get_transaction_by_hash(hash).await,
            Self::Memory(_) => {
                let value = self
                    .raw_request("eth_getTransactionByHash".into(), json!([hash]))
                    .await?;
                serde_json::from_value(value).map_err(|e| RpcError::DeserError {
                    err: e,
                    text: String::new(),
                })
            }
        }
    }
}

pub(crate) type Handler = Arc<dyn Fn(&Value) -> Reply + Send + Sync>;
static HANDLERS: LazyLock<Mutex<HashMap<String, Handler>>> = LazyLock::new(Default::default);

fn lookup(url: &str) -> Option<Handler> {
    HANDLERS.lock().unwrap().get(url).cloned()
}

const SUBCALL: &str = "mc3";
pub(crate) const MULTICALL3_CODE: &[u8] = include_bytes!("fixtures/multicall3.bin");

/// 목 Multicall3 가 풀어 낸 하위 요청인지 구분한다(실제 RPC 호출 수를 셀 때 뺀다).
pub(crate) fn is_subcall(req: &Value) -> bool {
    req["id"] == SUBCALL
}

fn address_of(v: &Value) -> Option<Address> {
    v.as_str()?.parse().ok()
}

async fn ask(handler: &Handler, method: &str, params: Value) -> Result<Value, Reply> {
    let req = json!({"jsonrpc":"2.0","id":SUBCALL,"method":method,"params":params});
    match handler(&req) {
        Reply::Ok(v) => Ok(v),
        Reply::Delay(wait, v) => {
            tokio::time::sleep(wait).await;
            Ok(v)
        }
        other => Err(other),
    }
}

// 깨진 값은 바깥 응답으로 그대로 돌려 실제 노드처럼 형식 오류로 막히게 한다.
fn word_bytes(value: Value) -> Result<Option<Vec<u8>>, Reply> {
    let parsed = value
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .and_then(|s| U256::from_str_radix(s, 16).ok());
    match parsed {
        Some(w) => Ok(Some(w.to_be_bytes::<32>().to_vec())),
        None => Err(Reply::Ok(value)),
    }
}

async fn sub_multicall3(handler: &Handler, input: &[u8], tag: &Value) -> Result<Option<Vec<u8>>, Reply> {
    let selector: [u8; 4] = input[..4].try_into().unwrap();
    let block = || ask(handler, "eth_getBlockByNumber", json!([tag, false]));
    let value = match selector {
        s if s == M::getChainIdCall::SELECTOR => ask(handler, "eth_chainId", json!([])).await?,
        s if s == M::getBlockNumberCall::SELECTOR => block().await?["number"].clone(),
        s if s == M::getCurrentBlockTimestampCall::SELECTOR => block().await?["timestamp"].clone(),
        s if s == M::getEthBalanceCall::SELECTOR => {
            let addr = M::getEthBalanceCall::abi_decode(input).unwrap().addr;
            ask(handler, "eth_getBalance", json!([addr, tag])).await?
        }
        other => panic!("unexpected multicall3 selector {}", alloy::hex::encode(other)),
    };
    word_bytes(value)
}

// 코드 없는 주소 호출은 EVM 과 같이 빈 데이터로 성공한다.
async fn sub_contract(handler: &Handler, call: &M::Call3, tag: &Value) -> Result<Option<Vec<u8>>, Reply> {
    if ask(handler, "eth_getCode", json!([call.target, tag])).await? == json!("0x") {
        return Ok(Some(vec![]));
    }
    let tx = json!({"to": call.target, "input": alloy::hex::encode_prefixed(&call.callData)});
    match ask(handler, "eth_call", json!([tx, tag])).await {
        Ok(v) => match v.as_str().and_then(|s| alloy::hex::decode(s).ok()) {
            Some(out) => Ok(Some(out)),
            None => Err(Reply::Ok(v)),
        },
        Err(Reply::Revert(_) | Reply::Error(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

pub(crate) async fn dispatch_multicall3(handler: &Handler, req: &Value) -> Reply {
    let raw = alloy::hex::decode(data(req)).unwrap();
    let calls = M::aggregate3Call::abi_decode(&raw).unwrap().calls;
    let tag = req["params"][1].clone();
    let mut results = Vec::with_capacity(calls.len());
    for call in calls {
        let out = if call.target == MULTICALL3_ADDRESS {
            sub_multicall3(handler, &call.callData, &tag).await
        } else {
            sub_contract(handler, &call, &tag).await
        };
        let returned = match out {
            Ok(returned) => returned,
            Err(reply) => return reply,
        };
        if returned.is_none() && !call.allowFailure {
            return Reply::Revert("0x".into());
        }
        results.push(M::Result {
            success: returned.is_some(),
            returnData: returned.unwrap_or_default().into(),
        });
    }
    Reply::Ok(multicall_reply(&results))
}

pub(crate) fn multicall_reply(results: &[M::Result]) -> Value {
    json!(alloy::hex::encode_prefixed(
        M::aggregate3Call::abi_encode_returns(&results.to_vec())
    ))
}

async fn response(handler: &Handler, req: &Value) -> Option<(u16, String)> {
    let id = &req["id"];
    let reply = match handler(req) {
        Reply::Multicall => dispatch_multicall3(handler, req).await,
        other => other,
    };
    let value = match reply {
        Reply::Ok(v) => v,
        Reply::Error(msg) => {
            return Some((
                200,
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":msg}}).to_string(),
            ))
        }
        Reply::Revert(hex) => {
            return Some((
                200,
                json!({"jsonrpc":"2.0","id":id,"error":{"code":3,"message":"execution reverted","data":hex}})
                    .to_string(),
            ))
        }
        Reply::Http(status) => return Some((status, "{}".into())),
        Reply::Drop => return None,
        Reply::Broken => return Some((200, "{".into())),
        Reply::Delay(wait, v) => {
            tokio::time::sleep(wait).await;
            v
        }
        Reply::Multicall => unreachable!("nested multicall"),
    };
    Some((
        200,
        json!({"jsonrpc":"2.0","id":id,"result":value}).to_string(),
    ))
}

// 루프백 바인딩이 금지된 환경에서도 동일한 JSON-RPC 응답과 오류를 사용한다.
async fn respond(handler: &Handler, method: &str, params: Value) -> TransportResult<Value> {
    let req = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    let (status, body) = response(handler, &req)
        .await
        .ok_or_else(|| TransportErrorKind::custom_str("closed"))?;
    if status != 200 {
        return Err(TransportErrorKind::http_error(status, body));
    }
    let reply: Value = serde_json::from_str(&body).map_err(|e| RpcError::deser_err(e, &body))?;
    if let Some(error) = reply.get("error") {
        return Err(RpcError::ErrorResp(
            serde_json::from_value(error.clone()).unwrap(),
        ));
    }
    Ok(reply["result"].clone())
}

pub(crate) struct Server {
    pub url: String,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        HANDLERS.lock().unwrap().remove(&self.url);
    }
}

pub(crate) async fn serve(f: impl Fn(&Value) -> Reply + Send + Sync + 'static) -> Server {
    let handler: Handler = Arc::new(f);
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let url = format!("mock://{}", rand::random::<u64>());
            HANDLERS.lock().unwrap().insert(url.clone(), handler);
            return Server { url, task: None };
        }
        Err(e) => panic!("{e}"),
    };
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut header = vec![];
                while !header.ends_with(b"\r\n\r\n") {
                    let Ok(b) = stream.read_u8().await else {
                        return;
                    };
                    header.push(b);
                }
                let len = String::from_utf8_lossy(&header)
                    .to_lowercase()
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap();
                let mut body = vec![0; len];
                if stream.read_exact(&mut body).await.is_err() {
                    return;
                }
                let req = serde_json::from_slice(&body).unwrap();
                if let Some((code, data)) = response(&handler, &req).await {
                    let reply = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len());
                    let _ = stream.write_all(reply.as_bytes()).await;
                }
            });
        }
    });
    Server {
        url,
        task: Some(task),
    }
}

const FROM: Address = Address::repeat_byte(0x11);
const TO: Address = Address::repeat_byte(0x22);
const ORACLE: &str = "0x420000000000000000000000000000000000000f";

fn word(n: impl Into<U256>) -> Value {
    json!(format!("{:#066x}", n.into()))
}

// 매번 현재 시각을 써서 느린 CI 에서도 블록이 오래된 것으로 보이지 않게 한다.
fn block(n: u64) -> Value {
    block_at(n, now_secs())
}

fn block_at(n: u64, timestamp: u64) -> Value {
    json!({"number":format!("{n:#x}"), "hash":word(U256::from(n)), "timestamp":format!("{timestamp:#x}"),
        "baseFeePerGas":"0xa", "transactions":[{"type":"0x7e"}]})
}

pub(crate) fn data(req: &Value) -> &str {
    req["params"][0]["input"]
        .as_str()
        .or_else(|| req["params"][0]["data"].as_str())
        .unwrap_or("0x")
}

pub(crate) fn normal(req: &Value, chain: ChainConfig) -> Reply {
    normal_at(req, chain, now_secs())
}

fn normal_at(req: &Value, chain: ChainConfig, timestamp: u64) -> Reply {
    use alloy::sol_types::eip712_domain;
    let p = &req["params"];
    Reply::Ok(match req["method"].as_str().unwrap() {
        "eth_chainId" => json!(format!("{:#x}", chain.chain_id)),
        "eth_getBlockByNumber" => block_at(42, timestamp),
        "eth_getBalance" => json!("0x10000000000000000"),
        "eth_getTransactionCount" => json!("0x7"),
        "eth_estimateGas" => json!("0x5208"),
        "eth_maxPriorityFeePerGas" => json!("0x2"),
        "eth_getTransactionByHash" => Value::Null,
        "eth_call" if address_of(&p[0]["to"]) == Some(MULTICALL3_ADDRESS) => return Reply::Multicall,
        "eth_getCode" => {
            if address_of(&p[0]) == Some(MULTICALL3_ADDRESS) {
                json!(alloy::hex::encode_prefixed(MULTICALL3_CODE))
            } else if p[0] == json!(chain.usdc_address) || p[0] == ORACLE {
                json!("0x6000")
            } else {
                json!("0x")
            }
        }
        "eth_call" => {
            let input = data(req);
            if input == "0x"
                || input == alloy::hex::encode_prefixed(kura_shared::erc8021::kura_data_suffix())
            {
                json!("0x")
            } else {
                match input.get(..10).unwrap_or(input) {
                    "0x70a08231" => word(U256::from(1_000_000)),
                    "0x3644e515" => json!(eip712_domain! {
                        name: chain.usdc_eip712_name, version: chain.usdc_eip712_version,
                        chain_id: chain.chain_id, verifying_contract: chain.usdc_address,
                    }
                    .separator()),
                    "0xa9059cbb" => word(U256::ONE),
                    "0x5c975abb" | "0xfe575a87" | "0xe94a0102" => word(U256::ZERO),
                    "0x49948e0e" => word(U256::from(17)),
                    unknown => panic!("unexpected calldata selector {unknown}"),
                }
            }
        }
        method => panic!("unexpected RPC {method}"),
    })
}

// 실제 명령과 같은 봉인 검증을 거치되 외부 네트워크를 사용하지 않는다.
pub(crate) fn payment_rpc(
    change: impl Fn(&Value) -> Option<Reply> + Send + Sync + 'static,
) -> Server {
    let chain = crate::chain::active_chain();
    // 한 테스트 안에서는 같은 블록 시각을 돌려 1초 경계의 가짜 리오그를 막는다.
    let base = now_secs();
    let url = format!("https://rpc-{}.invalid", rand::random::<u64>());
    let handler: Handler = Arc::new(move |req| {
        if let Some(reply) = change(req) {
            return reply;
        }
        match req["method"].as_str().unwrap() {
            "eth_sendRawTransaction" => Reply::Ok(json!(alloy::primitives::keccak256(
                alloy::hex::decode(req["params"][0].as_str().unwrap()).unwrap()
            ))),
            _ => normal_at(req, chain, base),
        }
    });
    HANDLERS.lock().unwrap().insert(url.clone(), handler);
    let mut settings = crate::settings::get_settings();
    settings.rpc_url = url.clone();
    crate::settings::set_settings(settings, Some("pw".into())).unwrap();
    Server { url, task: None }
}

async fn fixture(change: impl Fn(&Value) -> Option<Reply> + Send + Sync + 'static) -> Server {
    let base = now_secs();
    serve(move |req| change(req).unwrap_or_else(|| normal_at(req, BASE_SEPOLIA, base))).await
}

async fn eth(url: &str) -> Result<SimulationPreview, SimError> {
    simulate_eth_transfer(url, BASE_SEPOLIA, FROM, TO, U256::ONE, None).await
}
async fn usdc(url: &str) -> Result<SimulationPreview, SimError> {
    simulate_usdc_transfer(url, BASE_SEPOLIA, FROM, TO, U256::ONE, None).await
}
async fn x402(url: &str) -> Result<SimulationPreview, SimError> {
    simulate_x402_preview(url, BASE_SEPOLIA, FROM, TO, U256::ONE).await
}
fn draft() -> AuthorizationPrecheck {
    AuthorizationPrecheck {
        from: FROM,
        to: TO,
        value: U256::ONE,
        nonce: B256::repeat_byte(0x42),
        valid_after: U256::ZERO,
        valid_before: U256::from(now_secs() + 600),
    }
}

#[tokio::test]
async fn eth_and_usdc_project_checked_deltas_and_l1_l2_fees() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let base = now_secs();
    let server = fixture(move |r| {
        (r["method"] == "eth_getBlockByNumber").then(|| Reply::Ok(block_at(42, base)))
    })
    .await;
    let p = serde_json::to_value(eth(&server.url).await.unwrap()).unwrap();
    assert_eq!(p["status"], "ok");
    assert_eq!(p["evidence"], "rpc_simulated");
    assert_eq!(p["blockNumber"], "42");
    assert_eq!(p["blockTimestamp"], base);
    assert_eq!(p["gasEstimate"], "21000");
    assert_eq!(p["estimatedFeeWei"], "252017");
    assert_eq!(p["feeCeilingWei"], "462017");
    assert_eq!(p["changes"][0]["delta"], "-252018");
    assert_eq!(p["changes"][1]["delta"], "1");
    assert_eq!(p["changes"][1]["before"], "18446744073709551616");
    assert_eq!(p["changes"][1]["estimated"], true);
    let p = usdc(&server.url).await.unwrap();
    assert_eq!(p.changes.len(), 3);
    assert_eq!(p.changes[0].delta, "-1");
    assert_eq!(p.changes[1].after, "1000001");
    assert_eq!(p.changes[2].delta, "-252017");
    let p = simulate_eth_transfer(&server.url, BASE_SEPOLIA, FROM, TO, U256::ONE, Some(30_000))
        .await
        .unwrap();
    assert_eq!(p.fee_ceiling_wei.as_deref(), Some("660017"));
    assert_eq!(
        simulate_eth_transfer(&server.url, BASE_SEPOLIA, FROM, TO, U256::ONE, Some(20_999))
            .await
            .unwrap_err()
            .code,
        "GAS_LIMIT"
    );
}

#[tokio::test]
async fn payment_validation_and_exact_fee_ceiling() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for (to, amount) in [
        (Address::ZERO, U256::ONE),
        (FROM, U256::ONE),
        (TO, U256::ZERO),
    ] {
        assert_eq!(
            simulate_eth_transfer("", BASE_SEPOLIA, FROM, to, amount, None)
                .await
                .unwrap_err()
                .code,
            "INVALID_PAYMENT"
        );
        assert!(
            simulate_usdc_transfer("", BASE_SEPOLIA, FROM, to, amount, None)
                .await
                .is_err()
        );
        assert!(simulate_x402_preview("", BASE_SEPOLIA, FROM, to, amount)
            .await
            .is_err());
    }
    for balance in [1, 462017, 462018] {
        let f = fixture(move |r| {
            (r["method"] == "eth_getBalance").then(|| Reply::Ok(json!(format!("{balance:#x}"))))
        })
        .await;
        assert_eq!(eth(&f.url).await.is_ok(), balance == 462018);
        assert_eq!(usdc(&f.url).await.is_ok(), balance >= 462017);
    }
    let f = fixture(|r| (r["method"] == "eth_getBalance").then(|| Reply::Ok(json!("0x0")))).await;
    assert_eq!(usdc(&f.url).await.unwrap_err().code, "ETH_BALANCE");
    let p = x402(&f.url).await.unwrap();
    assert_eq!(p.evidence, "precheck");
    assert_eq!(p.estimated_fee_wei.as_deref(), Some("0"));
    assert_eq!(p.fee_ceiling_wei.as_deref(), Some("0"));
    assert_eq!(p.changes[1].role, "seller");
    assert!(p.changes.iter().all(|c| c.token == "USDC"));
}

#[test]
fn overflow_or_inconsistent_fee_is_never_wrapped() {
    let fees = fees::Fees {
        gas_estimate: 1,
        ceiling: U256::ONE,
        estimated: U256::ONE,
    };
    assert_eq!(
        eval::eth(U256::MAX, U256::ZERO, U256::MAX, fees).unwrap_err(),
        SimError::OVERFLOW
    );
    assert_eq!(
        eval::eth(U256::MAX, U256::MAX, U256::ONE, fees).unwrap_err(),
        SimError::OVERFLOW
    );
    assert_eq!(
        eval::usdc(U256::MAX, U256::MAX, U256::ONE, None).unwrap_err(),
        SimError::OVERFLOW
    );
    let bad = fees::Fees {
        ceiling: U256::ZERO,
        ..fees
    };
    assert_eq!(
        eval::eth(U256::MAX, U256::ONE, U256::ONE, bad)
            .unwrap_err()
            .status,
        SimulationStatus::Mismatch
    );
    assert!(fees::prices(U256::MAX, U256::ONE).is_err());
    assert!(fees::prices(U256::ZERO, U256::MAX).is_err());
}

#[tokio::test]
async fn oracle_revert_bad_abi_and_overflow_block_only_code_free_mock_uses_zero() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for (mode, code) in [(0, "L1_FEE"), (1, "L1_FEE"), (2, "OVERFLOW")] {
        let f = fixture(move |r| {
            data(r).starts_with("0x49948e0e").then(|| match mode {
                0 => Reply::Error("execution reverted"),
                1 => Reply::Ok(json!("0x")),
                _ => Reply::Ok(word(U256::MAX)),
            })
        })
        .await;
        let err = eth(&f.url).await.unwrap_err();
        assert_eq!(err.code, code);
        if mode < 2 {
            assert_eq!(err.status, SimulationStatus::Unavailable);
        }
    }
    let f = fixture(|r| {
        (r["method"] == "eth_getCode" && r["params"][0] == ORACLE).then(|| Reply::Ok(json!("0x")))
    })
    .await;
    assert_eq!(
        eth(&f.url).await.unwrap().estimated_fee_wei.as_deref(),
        Some("252000")
    );
}

#[tokio::test]
async fn contracts_reverts_and_unverifiable_retained_eth_block() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for revert in [true, false] {
        let server = fixture(move |r| {
            if r["method"] == "eth_getCode" && r["params"][0] == json!(TO) {
                return Some(Reply::Ok(json!("0x6000")));
            }
            (revert && r["method"] == "eth_call").then_some(Reply::Error("execution reverted"))
        })
        .await;
        let e = eth(&server.url).await.unwrap_err();
        assert_eq!(
            e.status,
            if revert {
                SimulationStatus::Failed
            } else {
                SimulationStatus::Unavailable
            }
        );
    }
}

#[tokio::test]
async fn both_usdc_paths_reject_missing_code_restrictions_and_invalid_returns() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for (selector, output, expected) in [
        ("0x5c975abb", word(U256::ONE), "PAUSED"),
        ("0x5c975abb", word(U256::from(2)), "ABI_BOOL"),
        ("0x70a08231", word(U256::ZERO), "USDC_BALANCE"),
        ("0x70a08231", json!("0x01"), "ABI_WORD"),
        ("0xa9059cbb", word(U256::ZERO), "USDC_TRANSFER"),
        ("0xa9059cbb", word(U256::from(2)), "USDC_TRANSFER"),
        ("0xa9059cbb", json!("0x"), "USDC_TRANSFER"),
        ("0xa9059cbb", json!("0x01"), "USDC_TRANSFER"),
        (
            "0xa9059cbb",
            json!(format!("0x{}01", "00".repeat(32))),
            "USDC_TRANSFER",
        ),
    ] {
        let f = fixture(move |r| {
            (r["method"] == "eth_call" && data(r).starts_with(selector))
                .then(|| Reply::Ok(output.clone()))
        })
        .await;
        assert_eq!(usdc(&f.url).await.unwrap_err().code, expected);
        assert_eq!(x402(&f.url).await.unwrap_err().code, expected);
    }
    for address in [FROM, TO] {
        let f = fixture(move |r| {
            (data(r).starts_with("0xfe575a87") && data(r).ends_with(&alloy::hex::encode(address)))
                .then(|| Reply::Ok(word(U256::ONE)))
        })
        .await;
        assert_eq!(usdc(&f.url).await.unwrap_err().code, "BLACKLISTED");
        assert_eq!(x402(&f.url).await.unwrap_err().code, "BLACKLISTED");
    }
    let f = fixture(|r| {
        (r["method"] == "eth_getCode" && r["params"][0] == json!(BASE_SEPOLIA.usdc_address))
            .then(|| Reply::Ok(json!("0x")))
    })
    .await;
    assert_eq!(usdc(&f.url).await.unwrap_err().code, "USDC_CODE");
    assert_eq!(x402(&f.url).await.unwrap_err().code, "USDC_CODE");
    let f = fixture(|r| {
        (r["method"] == "eth_call" && data(r).starts_with("0xa9059cbb"))
            .then_some(Reply::Error("execution reverted"))
    })
    .await;
    assert_eq!(usdc(&f.url).await.unwrap_err().code, "EXECUTION_FAILED");
    assert_eq!(x402(&f.url).await.unwrap_err().code, "EXECUTION_FAILED");
}

#[tokio::test]
async fn x402_rejects_delegation_wrong_domain_and_used_or_malformed_nonce() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fixture(|r| {
        (r["method"] == "eth_getCode" && r["params"][0] == json!(FROM))
            .then(|| Reply::Ok(json!("0xef0100")))
    })
    .await;
    assert_eq!(x402(&f.url).await.unwrap_err().code, "DELEGATED_ACCOUNT");
    let f = fixture(|r| {
        data(r)
            .starts_with("0x3644e515")
            .then(|| Reply::Ok(word(U256::ZERO)))
    })
    .await;
    assert_eq!(
        x402(&f.url).await.unwrap_err(),
        SimError::mismatch("DOMAIN_SEPARATOR")
    );
    for (result, code) in [
        (word(U256::ONE), "AUTHORIZATION_USED"),
        (json!("0x"), "ABI_WORD"),
        (word(U256::from(2)), "ABI_BOOL"),
    ] {
        let f = fixture(move |r| {
            data(r)
                .starts_with("0xe94a0102")
                .then(|| Reply::Ok(result.clone()))
        })
        .await;
        x402(&f.url).await.unwrap();
        assert_eq!(
            simulate_x402_presign(&f.url, BASE_SEPOLIA, &draft(), now_secs())
                .await
                .unwrap_err()
                .code,
            code
        );
    }
}

#[tokio::test]
async fn presign_enforces_strict_time_boundaries_and_clock_skew() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    // 블록 시각과 경계값을 같은 기준 시각에 묶어 초가 바뀌어도 1초 경계가 흔들리지 않게 한다.
    let base = now_secs();
    let f = fixture(move |r| {
        (r["method"] == "eth_getBlockByNumber").then(|| Reply::Ok(block_at(42, base)))
    })
    .await;
    for (after, before, now, ok) in [
        (base, base + 600, base, false),
        (base + 1, base + 600, base, false),
        (0, base, base, false),
        (0, base - 1, base, false),
        (0, base + 59, base, false),
        (base - 1, base + 60, base, true),
        (0, base + 600, base + 60, true),
        (0, base + 600, base - 60, true),
        (0, base + 600, base + 61, false),
        (0, base + 600, base - 61, false),
    ] {
        let draft = AuthorizationPrecheck {
            valid_after: U256::from(after),
            valid_before: U256::from(before),
            ..draft()
        };
        let result = simulate_x402_presign(&f.url, BASE_SEPOLIA, &draft, now).await;
        assert_eq!(result.is_ok(), ok);
        if !ok {
            assert_eq!(result.unwrap_err().code, "AUTHORIZATION_TIME");
        }
    }
}

#[tokio::test]
async fn rpc_only_sees_pinned_reads_and_unsigned_proxy_calls() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let log = Arc::new(Mutex::new(vec![]));
    let requests = log.clone();
    let f = fixture(move |r| {
        requests.lock().unwrap().push(r.clone());
        None
    })
    .await;
    x402(&f.url).await.unwrap();
    simulate_x402_presign(&f.url, BASE_SEPOLIA, &draft(), now_secs())
        .await
        .unwrap();
    let requests = log.lock().unwrap();
    let mut states = 0;
    let mut transfers = 0;
    let mut batches = 0;
    for req in requests.iter() {
        let p = &req["params"];
        match req["method"].as_str().unwrap() {
            "eth_chainId" => assert_eq!(p, &json!([])),
            "eth_getBlockByNumber" => {
                assert!(p == &json!(["latest", false]) || p == &json!(["0x2a", false]))
            }
            "eth_getCode" => assert_eq!(p[1], "0x2a"),
            "eth_call" => {
                assert_eq!(p[1], "0x2a");
                let input = data(req);
                assert!(p[0].as_object().unwrap().keys().all(|k| matches!(
                    k.as_str(),
                    "from" | "to" | "input" | "data" | "value" | "chainId"
                )));
                if address_of(&p[0]["to"]) == Some(MULTICALL3_ADDRESS) {
                    // 묶음 조회는 서명자 주체 없이 USDC 읽기만 담고, 하위 호출 하나라도 실패하면 전체를 막는다.
                    batches += 1;
                    assert!(!is_subcall(req) && p[0].get("from").is_none());
                    let raw = alloy::hex::decode(input).unwrap();
                    let calls = M::aggregate3Call::abi_decode_validate(&raw).unwrap().calls;
                    assert!(calls
                        .iter()
                        .all(|c| c.target == BASE_SEPOLIA.usdc_address && !c.allowFailure));
                    continue;
                }
                assert_eq!(p[0]["to"], json!(BASE_SEPOLIA.usdc_address));
                let len = match &input[..10] {
                    "0x3644e515" | "0x5c975abb" => 4,
                    "0x70a08231" | "0xfe575a87" => 36,
                    "0xe94a0102" => {
                        states += 1;
                        assert_eq!(&input[34..74], alloy::hex::encode(FROM));
                        assert_eq!(&input[74..], alloy::hex::encode(draft().nonce));
                        68
                    }
                    "0xa9059cbb" => {
                        use alloy::sol_types::SolCall;
                        transfers += 1;
                        assert_eq!(p[0]["from"], json!(FROM));
                        let raw = alloy::hex::decode(input).unwrap();
                        // x402 대리 호출에는 ERC-8021 접미사를 섞지 않는다.
                        assert!(crate::transfer::prepare::decode_transfer(&raw).is_err());
                        let call = crate::chain::IERC20::transferCall::abi_decode_validate(&raw)
                            .unwrap();
                        assert_eq!((call.to, call.amount), (TO, U256::ONE));
                        68
                    }
                    _ => panic!("unexpected selector"),
                };
                assert_eq!(input.len(), 2 + 2 * len);
            }
            _ => panic!("unexpected RPC"),
        }
    }
    assert_eq!((states, transfers, batches), (1, 2, 2));
}

#[tokio::test]
async fn state_is_reloaded_on_reorg_and_stops_after_second_mismatch() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    use std::sync::atomic::{AtomicU64, Ordering};
    for twice in [false, true] {
        let attempts = Arc::new(AtomicU64::new(0));
        let latest = attempts.clone();
        let base = now_secs();
        let f = fixture(move |r| {
            let p = &r["params"];
            if r["method"] == "eth_getBlockByNumber" && p[0] == "latest" {
                return Some(Reply::Ok(block_at(42 + latest.fetch_add(1, Ordering::SeqCst), base)));
            }
            let n = 41 + latest.load(Ordering::SeqCst);
            let tag = format!("{n:#x}");
            match r["method"].as_str().unwrap() {
                "eth_getBlockByNumber" => {
                    assert_eq!(p[0], tag);
                    let mut b = block_at(n, base);
                    if n == 42 || twice {
                        b["hash"] = word(U256::MAX);
                    }
                    return Some(Reply::Ok(b));
                }
                "eth_getCode" | "eth_getBalance" | "eth_call" | "eth_estimateGas" => {
                    assert_eq!(p[1], tag)
                }
                _ => {}
            }
            None
        })
        .await;
        let result = usdc(&f.url).await;
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        if twice {
            assert_eq!(result.unwrap_err().status, SimulationStatus::Unavailable);
        } else {
            assert_eq!(result.unwrap().block_number, "43");
        }
    }
}

#[tokio::test]
async fn different_chain_rate_limit_and_malformed_responses_block() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = serve(|_| Reply::Ok(json!("0x1"))).await;
    for err in [eth(&f.url).await, usdc(&f.url).await, x402(&f.url).await] {
        assert_eq!(err.unwrap_err(), SimError::failed("CHAIN_ID"));
    }
    for mode in 0..4 {
        let f = serve(move |_| match mode {
            0 => Reply::Http(429),
            1 => Reply::Broken,
            2 => Reply::Ok(json!("0x")),
            _ => Reply::Drop,
        })
        .await;
        let err = eth(&f.url).await.unwrap_err();
        assert_eq!(err.status, SimulationStatus::Unavailable);
        let p = serde_json::to_value(SimulationPreview::blocked(err, false)).unwrap();
        assert_eq!(p["status"], "unavailable");
        assert!(p["errorCode"].is_string());
        assert!(p["changes"].as_array().unwrap().is_empty());
    }
}

#[tokio::test]
async fn individual_call_times_out() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = serve(|_| Reply::Delay(Duration::from_secs(8), Value::Null)).await;
    assert_eq!(eth(&f.url).await.unwrap_err().code, "TIMEOUT");
}

#[tokio::test]
async fn total_timeout_covers_multiple_successful_calls() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = serve(|r| match normal(r, BASE_SEPOLIA) {
        Reply::Ok(v) if !is_subcall(r) => Reply::Delay(Duration::from_millis(3200), v),
        other => other,
    })
    .await;
    let start = tokio::time::Instant::now();
    assert_eq!(x402(&f.url).await.unwrap_err().code, "TIMEOUT");
    assert!(start.elapsed() >= Duration::from_secs(12));
}

#[test]
fn verify_two_chain_fixtures_reject_malleability_and_changed_fields() {
    let contracts: Value = serde_json::from_str(include_str!(
        "../../../packages/kura-shared/fixtures/x402_contract.json"
    ))
    .unwrap();
    for chain in [BASE_MAINNET, BASE_SEPOLIA] {
        let p = &contracts["payments"][chain.chain_id.to_string()];
        let a = &p["authorization"];
        let from = a["from"].as_str().unwrap().parse().unwrap();
        let to = a["to"].as_str().unwrap().parse().unwrap();
        let nonce = a["nonce"].as_str().unwrap().parse().unwrap();
        let value = U256::from(1_234_567);
        let before = U256::from(1_700_000_600u64);
        let sig: [u8; 65] = alloy::hex::decode_to_array(p["signature"].as_str().unwrap()).unwrap();
        let verify = |c, sender, amount, nonce, s: &[u8; 65]| {
            verify_local_x402_signature(c, sender, to, amount, U256::ZERO, before, nonce, s)
        };
        verify(chain, from, value, nonce, &sig).unwrap();
        for invalid in [
            ChainConfig {
                usdc_eip712_name: "invalid",
                ..chain
            },
            ChainConfig {
                usdc_eip712_version: "3",
                ..chain
            },
            ChainConfig {
                usdc_address: TO,
                ..chain
            },
            ChainConfig {
                chain_id: 1,
                ..chain
            },
            if chain.testnet {
                BASE_MAINNET
            } else {
                BASE_SEPOLIA
            },
        ] {
            assert!(verify(invalid, from, value, nonce, &sig).is_err());
        }
        assert!(verify(chain, FROM, value, nonce, &sig).is_err());
        assert!(verify(chain, from, U256::ONE, nonce, &sig).is_err());
        assert!(verify(chain, from, value, B256::ZERO, &sig).is_err());
        for v in [0, 1, 26, 29, 255] {
            let mut bad = sig;
            bad[64] = v;
            assert!(verify(chain, from, value, nonce, &bad).is_err());
        }
        for i in [0, 32] {
            let mut bad = sig;
            bad[i..i + 32].fill(0);
            assert!(verify(chain, from, value, nonce, &bad).is_err());
        }
        let order = U256::from_str_radix(
            "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141",
            16,
        )
        .unwrap();
        let mut high = sig;
        high[32..64]
            .copy_from_slice(&(order - U256::from_be_slice(&sig[32..64])).to_be_bytes::<32>());
        high[64] = 55 - sig[64];
        assert!(verify(chain, from, value, nonce, &high).is_err());
    }
}

#[test]
fn same_id_does_not_bind_a_changed_request() {
    let test_digest = crate::ipc::review::request_digest;
    let req: crate::ipc::PaymentRequest = serde_json::from_value(json!({
        "id":"id","kind":"x402","chain_id":8453,"account":0,"from":FROM,
        "token":"USDC","to":TO,"amount":"1","memo":"","resource":"https://example.org","created":1,
    }))
    .unwrap();
    let original = test_digest(&req);
    let mut next = req.clone();
    next.lease = !next.lease;
    assert_eq!(original, test_digest(&next));
    next.amount = "2".into();
    assert_ne!(original, test_digest(&next));
    next = req.clone();
    next.to = FROM.to_string();
    assert_ne!(original, test_digest(&next));
    next = req;
    next.taint = crate::policy::TaintEvidence::clean();
    assert_ne!(original, test_digest(&next));
}

#[tokio::test]
async fn preview_rejects_unknown_kind_and_non_usdc_authorizations() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fixture(|_| None).await;
    let to = TO.to_string();
    let check =
        |kind, token| preview::simulate(&f.url, FROM, BASE_SEPOLIA, kind, token, &to, "0.000001");
    assert_eq!(check("x402", "USDC").await.unwrap().changes[0].delta, "-1");
    for (kind, token) in [("x402", "ETH"), ("x402", "DAI"), ("unknown", "USDC")] {
        assert_eq!(
            check(kind, token).await.unwrap_err().code,
            "INVALID_PAYMENT"
        );
    }
}

#[tokio::test]
async fn invalid_rpc_fields_and_unavailable_estimates_block() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for mode in 0..5 {
        let f = fixture(move |r| {
            let method = r["method"].as_str()?;
            match (mode, method) {
                (0, "eth_getBlockByNumber") => {
                    Some(Reply::Ok(json!({"number":"0x2a","hash":"0x1234"})))
                }
                (1, "eth_getCode") => Some(Reply::Ok(json!("0x0x"))),
                (2, "eth_getBalance") => Some(Reply::Ok(json!("-1"))),
                (3, "eth_estimateGas") => Some(Reply::Error("rate limited")),
                (4, "eth_maxPriorityFeePerGas") => Some(Reply::Ok(Value::Null)),
                _ => None,
            }
        })
        .await;
        assert_eq!(
            eth(&f.url).await.unwrap_err().status,
            SimulationStatus::Unavailable
        );
    }
}

#[tokio::test]
async fn stale_or_future_blocks_are_unavailable_for_both_transfers() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for timestamp in [now_secs() - 121, now_secs() + 600] {
        let server = fixture(move |r| {
            (r["method"] == "eth_getBlockByNumber").then(|| {
                let mut head = block(42);
                head["timestamp"] = json!(format!("{timestamp:#x}"));
                Reply::Ok(head)
            })
        })
        .await;
        for result in [eth(&server.url).await, usdc(&server.url).await] {
            assert_eq!(result.unwrap_err(), SimError::unavailable("STALE_BLOCK"));
        }
    }
}

#[tokio::test]
async fn seal_blocked_stops_simulation_rpc_before_and_during_calls() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let _serial = crate::finance::TEST_GATE.lock().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let server = fixture(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        None
    })
    .await;
    crate::finance::FINANCE_GATE.set_seal_blocked(true);
    let err = eth(&server.url).await.unwrap_err();
    crate::finance::FINANCE_GATE.set_seal_blocked(false);
    assert_eq!(err, SimError::unavailable(crate::seal::gate::BLOCKED));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // 시뮬레이션 도중 봉인이 차단되면 이후 RPC 요청을 즉시 중단한다.
    let mid_calls = Arc::new(AtomicUsize::new(0));
    let seen = mid_calls.clone();
    let mid_server = fixture(move |r| {
        seen.fetch_add(1, Ordering::SeqCst);
        if r["method"] == "eth_getBlockByNumber" {
            crate::finance::FINANCE_GATE.set_seal_blocked(true);
        }
        None
    })
    .await;
    let mid_err = eth(&mid_server.url).await.unwrap_err();
    crate::finance::FINANCE_GATE.set_seal_blocked(false);
    assert_eq!(mid_err, SimError::unavailable(crate::seal::gate::BLOCKED));
    assert_eq!(mid_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn direct_transfers_attach_erc8021_suffix_while_contract_eth_probe_stays_plain() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let suffix = kura_shared::erc8021::kura_data_suffix();
    let suffix_hex = alloy::hex::encode_prefixed(suffix);

    // 1) EOA ETH 송금: estimateGas·eth_call 모두 Kura 29B 접미사가 붙는다.
    let eth_log = Arc::new(Mutex::new(vec![]));
    let log_ref = eth_log.clone();
    let f = fixture(move |r| {
        log_ref.lock().unwrap().push(r.clone());
        None
    })
    .await;
    eth(&f.url).await.unwrap();
    {
        let reqs = eth_log.lock().unwrap();
        let est = reqs
            .iter()
            .find(|r| r["method"] == "eth_estimateGas")
            .unwrap();
        assert_eq!(data(est), suffix_hex);
        let call = reqs
            .iter()
            .find(|r| r["method"] == "eth_call" && r["params"][0]["from"] == json!(FROM))
            .unwrap();
        assert_eq!(data(call), suffix_hex);
    }

    // 2) USDC 송금: estimateGas·eth_call 모두 68B transfer + 29B Kura 접미사(97B)가 붙는다.
    let usdc_log = Arc::new(Mutex::new(vec![]));
    let log_ref = usdc_log.clone();
    let f = fixture(move |r| {
        log_ref.lock().unwrap().push(r.clone());
        None
    })
    .await;
    usdc(&f.url).await.unwrap();
    {
        let reqs = usdc_log.lock().unwrap();
        let est = reqs
            .iter()
            .find(|r| r["method"] == "eth_estimateGas")
            .unwrap();
        let est_bytes = alloy::hex::decode(data(est)).unwrap();
        assert_eq!(est_bytes.len(), 68 + suffix.len());
        assert_eq!(
            crate::transfer::prepare::decode_transfer(&est_bytes).unwrap(),
            (TO, U256::ONE)
        );
        let call = reqs
            .iter()
            .find(|r| r["method"] == "eth_call" && r["params"][0]["from"] == json!(FROM))
            .unwrap();
        assert_eq!(data(call), data(est));
    }

    // 3) 컨트랙트 수신자 ETH 송금: 순수 ETH 호출로 판별 뒤 CONTRACT_RECIPIENT로 차단하고 estimateGas를 호출하지 않는다.
    let contract_log = Arc::new(Mutex::new(vec![]));
    let log_ref = contract_log.clone();
    let f = fixture(move |r| {
        log_ref.lock().unwrap().push(r.clone());
        (r["method"] == "eth_getCode" && r["params"][0] == json!(TO))
            .then(|| Reply::Ok(json!("0x6000")))
    })
    .await;
    assert_eq!(eth(&f.url).await.unwrap_err().code, "CONTRACT_RECIPIENT");
    let reqs = contract_log.lock().unwrap();
    let probe = reqs
        .iter()
        .find(|r| r["method"] == "eth_call" && r["params"][0]["from"] == json!(FROM))
        .unwrap();
    assert_eq!(data(probe), "0x");
    assert!(!reqs.iter().any(|r| r["method"] == "eth_estimateGas"));
}

fn is_batch(r: &Value) -> bool {
    r["method"] == "eth_call" && address_of(&r["params"][0]["to"]) == Some(MULTICALL3_ADDRESS)
}

fn is_multicall_code(r: &Value) -> bool {
    r["method"] == "eth_getCode" && address_of(&r["params"][0]) == Some(MULTICALL3_ADDRESS)
}

fn latest_balance() -> Vec<multicall::Call3> {
    vec![multicall::eth_balance(FROM)]
}

#[tokio::test]
async fn missing_or_tampered_multicall_code_fails_closed_without_fallback() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let mut flipped = MULTICALL3_CODE.to_vec();
    flipped[1234] ^= 0x01;
    let short = &MULTICALL3_CODE[..MULTICALL3_CODE.len() - 1];
    for code in [
        json!("0x"),
        json!(alloy::hex::encode_prefixed(&flipped)),
        json!(alloy::hex::encode_prefixed(short)),
    ] {
        let log = Arc::new(Mutex::new(vec![]));
        let seen = log.clone();
        let f = fixture(move |r| {
            seen.lock().unwrap().push(r.clone());
            is_multicall_code(r).then(|| Reply::Ok(code.clone()))
        })
        .await;
        for result in [eth(&f.url).await, usdc(&f.url).await, x402(&f.url).await] {
            assert_eq!(result.unwrap_err(), SimError::mismatch("MULTICALL_CODE"));
        }
        let err = multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await;
        assert_eq!(err.unwrap_err(), SimError::mismatch("MULTICALL_CODE"));
        // 묶음이 막혀도 개별 eth_getBalance · USDC eth_call 로 조용히 돌아가지 않는다.
        let log = log.lock().unwrap();
        assert!(!log.iter().any(|r| !is_subcall(r)
            && (r["method"] == "eth_getBalance"
                || (r["method"] == "eth_call" && !is_batch(r) && r["params"][0].get("from").is_none()))));
    }
    assert!(multicall::verify_code(MULTICALL3_CODE).is_ok());
}

#[tokio::test]
async fn multicall_result_count_and_failed_items_fail_closed() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for (delta, expected) in [
        (-1i64, SimError::mismatch("MULTICALL_RESPONSE")),
        (1, SimError::mismatch("MULTICALL_RESPONSE")),
        (0, SimError::failed("MULTICALL_FAILED")),
    ] {
        let f = fixture(move |r| {
            is_batch(r).then(|| {
                let raw = alloy::hex::decode(data(r)).unwrap();
                let n = M::aggregate3Call::abi_decode(&raw).unwrap().calls.len() as i64;
                let len = (n + delta) as usize;
                let results: Vec<_> = (0..len)
                    .map(|i| M::Result {
                        success: delta != 0 || i + 1 != len,
                        returnData: U256::ZERO.to_be_bytes::<32>().to_vec().into(),
                    })
                    .collect();
                Reply::Ok(multicall_reply(&results))
            })
        })
        .await;
        for result in [eth(&f.url).await, usdc(&f.url).await, x402(&f.url).await] {
            assert_eq!(result.unwrap_err(), expected);
        }
        let err = multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await;
        assert_eq!(err.unwrap_err(), expected);
    }
    let f = fixture(|r| is_batch(r).then(|| Reply::Ok(json!("0x1234")))).await;
    assert_eq!(usdc(&f.url).await.unwrap_err(), SimError::mismatch("MULTICALL_RESPONSE"));
}

#[tokio::test]
async fn latest_batch_checks_chain_in_the_same_response_and_caches_only_matching_code() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _serial = crate::finance::TEST_GATE.lock().await;
    let log = Arc::new(Mutex::new(vec![]));
    let wrong = Arc::new(AtomicBool::new(true));
    let (seen, other_chain) = (log.clone(), wrong.clone());
    let f = fixture(move |r| {
        if !is_subcall(r) {
            seen.lock().unwrap().push(r.clone());
        }
        (r["method"] == "eth_chainId" && other_chain.load(Ordering::SeqCst))
            .then(|| Reply::Ok(json!("0x2105")))
    })
    .await;
    let epoch = crate::finance::FINANCE_GATE.policy_epoch();
    let verified = || crate::rpc_pool::is_multicall_verified(&f.url, BASE_SEPOLIA.chain_id, epoch);
    let err = multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await;
    assert_eq!(err.unwrap_err(), SimError::failed("CHAIN_ID"));
    let (got, _) = multicall::read_multicall_latest_with_chain(&f.url, BASE_SEPOLIA, latest_balance())
        .await
        .unwrap();
    assert_eq!(got, BASE_MAINNET.chain_id);
    assert!(!verified());
    assert!(log.lock().unwrap().iter().all(|r| r["method"] != "eth_chainId"));

    wrong.store(false, Ordering::SeqCst);
    let res = multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await.unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(multicall::decode_word(&res[0]).unwrap(), U256::from(1u128 << 64));
    assert!(verified());
    log.lock().unwrap().clear();
    multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await.unwrap();
    {
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 1);
        assert!(is_batch(&log[0]) && log[0]["params"][1] == "latest");
    }
    // 확인해 둔 주소가 다른 체인을 답하면 결과를 버리고 체인 오류로 막으며 확인 캐시도 지운다.
    wrong.store(true, Ordering::SeqCst);
    let err = multicall::read_multicall_latest(&f.url, BASE_SEPOLIA, latest_balance()).await;
    assert_eq!(err.unwrap_err(), SimError::failed("CHAIN_ID"));
    assert!(!verified());
    crate::rpc_pool::invalidate_url(&f.url, epoch);
}

#[tokio::test]
async fn pinned_snapshot_verifies_multicall_code_once_in_the_same_round_trip() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let log = Arc::new(Mutex::new(vec![]));
    let seen = log.clone();
    let f = fixture(move |r| {
        if !is_subcall(r) {
            seen.lock().unwrap().push(r.clone());
        }
        None
    })
    .await;
    simulate_x402_presign(&f.url, BASE_SEPOLIA, &draft(), now_secs()).await.unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.iter().filter(|r| is_multicall_code(r)).count(), 1);
    assert_eq!(log.iter().filter(|r| is_batch(r)).count(), 1);
    // 서명 경로는 체인 ID → 최신 블록 → 고정 블록 조회 → 리오그 재확인 순서를 그대로 지킨다.
    let methods: Vec<_> = log.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(&methods[..2], ["eth_chainId", "eth_getBlockByNumber"]);
    assert_eq!(methods.last(), Some(&"eth_getBlockByNumber"));
    assert_eq!(log.last().unwrap()["params"][0], "0x2a");
}
