// 온체인 송금·제출 오류 분류·멱등 재제출·체인 에러 정리 단위 테스트.

use super::broadcast::{broadcast_via, unknown_send_message};
use super::fault::{classify_send_error, SendFault};
use super::prepare::Asset;
use super::*;
use crate::chain::{with_pinned_chain, BASE_SEPOLIA};
use crate::limits::parse_usdc_nonneg;
use crate::simulate::tests::{data, normal, serve, Reply, Server};
use alloy::primitives::U256;
use alloy::network::TransactionBuilder;
use alloy::primitives::address;
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use alloy::sol_types::SolCall;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

// RPC 체인 ID 가 선택된 체인과 다르면 오류를 반환한다.
#[test]
fn balance_refuses_other_chain_rpc() {
    assert!(rpc_chain_matches(84_532, 84_532).is_ok());
    assert!(rpc_chain_matches(8453, 8453).is_ok());
    assert!(rpc_chain_matches(8453, 84_532).is_err());
    assert!(rpc_chain_matches(1, 8453).is_err());
}

// USDC transfer calldata 가 표준 ERC20 ABI 인코딩(68바이트)과 일치한다.
#[test]
fn usdc_transfer_calldata_is_standard() {
    let to = address!("0x00000000000000000000000000000000000000Ad");
    let call = IERC20::transferCall {
        to,
        amount: U256::from(1_000_000u64),
    };
    let data = call.abi_encode();
    assert_eq!(&data[..4], &[0xa9, 0x05, 0x9c, 0xbb]);
    assert_eq!(data.len(), 68);
}

// 제출 오류가 Rejected / Unknown 으로 정확히 분류된다.
#[test]
fn send_errors_split_rejected_from_unknown() {
    use alloy::providers::transport::{RpcError, TransportError, TransportErrorKind};
    let resp = |msg: &str| -> TransportError {
        RpcError::ErrorResp(
            serde_json::from_str(&format!(r#"{{"code":-32000,"message":"{msg}"}}"#)).unwrap(),
        )
    };
    assert_eq!(
        classify_send_error(&resp("nonce too low")),
        SendFault::Unknown
    );
    assert_eq!(
        classify_send_error(&resp("insufficient funds for gas * price + value")),
        SendFault::Rejected
    );
    // 거절 접두사 뒤에 모호한 중계·네트워크 문구가 섞이면 Unknown으로 분류한다.
    for m in [
        "execution reverted: upstream timeout",
        "execution reverted: request timed out",
        "insufficient funds: connection reset by peer",
        "execution reverted: unexpected eof",
        "execution reverted: broken pipe",
        "execution reverted: 502 bad gateway",
        "execution reverted: 503 service unavailable",
        "execution reverted: 504 gateway timeout",
        "execution reverted: rate limit exceeded",
        "execution reverted: 429 too many requests",
        "execution reverted: already known",
        "execution reverted: known transaction",
        "nonce too low: next nonce 5, tx nonce 4",
    ] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
    }
    // 중계 타임아웃·내부 오류·408 -> Unknown.
    for m in [
        "request timed out",
        "upstream request timeout",
        "service unavailable",
        "Internal error",
    ] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
    }
    let internal: TransportError =
        RpcError::ErrorResp(serde_json::from_str(r#"{"code":-32603,"message":"boom"}"#).unwrap());
    assert_eq!(classify_send_error(&internal), SendFault::Unknown);
    assert_eq!(
        classify_send_error(&TransportErrorKind::http_error(408, String::new())),
        SendFault::Unknown
    );
    // 클라이언트별 중복 tx 문구 -> AlreadyKnown.
    for m in ["already known", "AlreadyKnown", "Known transaction: 0xabc"] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
    }
    // 알려지지 않은 거절 사유로는 미전송을 확정할 수 없다.
    for m in ["unknown transaction type", "Unknown transaction"] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
    }
    // HTTP 오류만으로는 하위 노드의 수신 여부를 모른다.
    assert_eq!(
        classify_send_error(&TransportErrorKind::http_error(429, String::new())),
        SendFault::Unknown
    );
    assert_eq!(
        classify_send_error(&TransportErrorKind::http_error(502, String::new())),
        SendFault::Unknown
    );
    assert_eq!(
        classify_send_error(&TransportErrorKind::custom_str("connection reset")),
        SendFault::Unknown
    );
    assert_eq!(classify_send_error(&RpcError::NullResp), SendFault::Unknown);
}

// --- 테스트용 로컬 가짜 JSON-RPC 서버 ---

#[derive(Clone, Copy)]
enum Act {
    /// 요청 수신 후 응답 없이 연결 종료.
    Drop,
    Http(u16),
    RpcErr(&'static str),
    Ok,
}

struct FakeRpc {
    server: Server,
    raws: Arc<Mutex<Vec<String>>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

async fn fake_rpc(script: Vec<Act>) -> FakeRpc {
    fake_rpc_with(script, |_| None).await
}

async fn fake_rpc_with(
    script: Vec<Act>,
    change: impl Fn(&Value) -> Option<Reply> + Send + Sync + 'static,
) -> FakeRpc {
    let raws = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let sent = raws.clone();
    let log = requests.clone();
    let script = Mutex::new(std::collections::VecDeque::from(script));
    let chain = active_chain();
    let server = serve(move |req| {
        log.lock().unwrap().push(req.clone());
        if req["method"] != "eth_sendRawTransaction" {
            return change(req).unwrap_or_else(|| normal(req, chain));
        }
        let raw = req["params"][0].as_str().unwrap();
        sent.lock().unwrap().push(raw.to_string());
        match script.lock().unwrap().pop_front().unwrap_or(Act::Drop) {
            Act::Drop => Reply::Drop,
            Act::Http(code) => Reply::Http(code),
            Act::RpcErr(msg) => Reply::Error(msg),
            Act::Ok => Reply::Ok(json!(alloy::primitives::keccak256(
                alloy::hex::decode(raw).unwrap()
            ))),
        }
    })
    .await;
    FakeRpc {
        server,
        raws,
        requests,
    }
}

fn native_tx() -> TransactionRequest {
    TransactionRequest::default()
        .with_to(Address::from([0x22u8; 20]))
        .with_value(U256::from(1u64))
        .with_input(kura_shared::erc8021::kura_data_suffix().to_vec())
}

// 제출된 raw tx 바이트가 모두 동일하며 해시와 일치하는지 검증한다.
fn assert_same_raw(f: &FakeRpc, hash: &str, sends: usize) {
    let raws = f.raws.lock().unwrap().clone();
    assert_eq!(raws.len(), sends, "제출 횟수");
    assert!(
        raws.windows(2).all(|w| w[0] == w[1]),
        "재제출은 같은 서명 바이트여야 한다"
    );
    let h = alloy::primitives::keccak256(alloy::hex::decode(&raws[0]).unwrap()).to_string();
    assert_eq!(h, hash, "해시는 제출한 바이트의 것이어야 한다");
}

#[tokio::test]
async fn ambiguous_resubmission_keeps_the_local_hash_and_reservation() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    for reply in ["already known", "relay refused", "nonce too low"] {
        let f = fake_rpc(vec![Act::Drop, Act::RpcErr(reply)]).await;
        let result = broadcast_via(
            &f.server.url,
            &PrivateKeySigner::random(),
            native_tx(),
            "ETH",
            || Ok(()),
            |_| true,
        )
        .await;
        let Err(SendError::Unknown { hash, .. }) = result else {
            panic!("{result:?}")
        };
        assert_same_raw(&f, &hash, 2);
    }
}

// 채우기 완료 후 제출 직전에 긴급 잠금이 켜져 있으면 제출하지 않고 실패한다.
#[tokio::test]
async fn lock_turned_on_before_submit_sends_nothing() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc(vec![Act::Ok]).await;
    let signer = PrivateKeySigner::random();
    match broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Err("locked".into()),
        |_| true,
    )
    .await
    {
        Err(SendError::Failed(_)) => {}
        other => panic!("확실한 실패여야 한다: {other:?}"),
    }
    assert!(f.raws.lock().unwrap().is_empty(), "제출이 나갔다");
}

// 응답이 두 번 모두 유실되면 tx 해시를 포함한 Unknown 을 반환한다.
#[tokio::test]
async fn lost_twice_is_unknown_with_the_hash() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc(vec![Act::Drop, Act::Drop]).await;
    let signer = PrivateKeySigner::random();
    let journaled = std::sync::Mutex::new(None::<String>);
    let sent = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |h| {
            *journaled.lock().unwrap() = Some(h.to_string());
            true
        },
    )
    .await;
    match sent {
        Err(SendError::Unknown { hash, msg }) => {
            assert_eq!(journaled.lock().unwrap().as_deref(), Some(hash.as_str()));
            assert!(msg.contains(&hash), "{msg}");
            assert_same_raw(&f, &hash, 2);
        }
        other => panic!("불명이어야 한다: {other:?}"),
    }
}

// 게이트웨이 5xx 후 재제출 성공 시 전송 성공으로 처리한다.
#[tokio::test]
async fn gateway_error_then_ok_is_sent() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc(vec![Act::Http(502), Act::Ok]).await;
    let signer = PrivateKeySigner::random();
    let hash = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| true,
    )
    .await
    .unwrap();
    assert_same_raw(&f, &hash, 2);
}

// 첫 제출 불명 뒤 긴급 잠금이 켜지면 재제출하지 않고 Unknown 을 반환한다.
#[tokio::test]
async fn lock_between_submits_stops_the_resubmit() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn locked_after_first() -> bool {
        CALLS.fetch_add(1, Ordering::SeqCst) >= 2
    }
    let f = fake_rpc(vec![Act::Http(502), Act::Ok]).await;
    let signer = PrivateKeySigner::random();
    match broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || {
            if locked_after_first() {
                Err("locked".into())
            } else {
                Ok(())
            }
        },
        |_| true,
    )
    .await
    {
        Err(SendError::Unknown { .. }) => {}
        other => panic!("불명이어야 한다: {other:?}"),
    }
    assert_eq!(f.raws.lock().unwrap().len(), 1, "재제출하면 안 된다");
    assert!(!f
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| r["method"] == "eth_getTransactionByHash"));
}

// 내역 선기록 실패 또는 선기록 중 긴급 잠금 발생 시 제출하지 않고 실패한다.
#[tokio::test]
async fn lock_during_journal_or_journal_failure_sends_nothing() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn locked_after_journal() -> bool {
        CALLS.fetch_add(1, Ordering::SeqCst) >= 1
    }
    let f = fake_rpc(vec![Act::Ok]).await;
    let signer = PrivateKeySigner::random();
    let r = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || {
            if locked_after_journal() {
                Err("locked".into())
            } else {
                Ok(())
            }
        },
        |_| true,
    )
    .await;
    assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
    let r = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| false,
    )
    .await;
    assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
    assert_eq!(f.raws.lock().unwrap().len(), 0, "제출하면 안 된다");
}

// 노드의 명시적 거절은 재제출 없이 즉시 실패한다.
#[tokio::test]
async fn node_rejection_is_final_and_not_resent() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc(vec![Act::RpcErr("insufficient funds")]).await;
    let signer = PrivateKeySigner::random();
    match broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| true,
    )
    .await
    {
        Err(SendError::Failed(_)) => {}
        other => panic!("확실한 실패여야 한다: {other:?}"),
    }
    assert_eq!(f.raws.lock().unwrap().len(), 1);
}

// 첫 제출의 nonce too low는 미전송으로 확정하지 않고 해시 조회 경로를 탄다.
#[tokio::test]
async fn first_nonce_too_low_looks_up_hash_and_stays_unknown_when_missing() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    // 해시 조회에 없으면 Unknown을 유지해 한도 오환불을 막는다.
    let f = fake_rpc(vec![
        Act::RpcErr("nonce too low"),
        Act::RpcErr("nonce too low"),
    ])
    .await;
    let signer = PrivateKeySigner::random();
    let result = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| true,
    )
    .await;
    let Err(SendError::Unknown { hash, .. }) = result else {
        panic!("불명이어야 한다: {result:?}");
    };
    assert_same_raw(&f, &hash, 2);
    assert!(f
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| r["method"] == "eth_getTransactionByHash"));

    // 해시 조회로 이미 제출된 거래가 확인되면 재제출 없이 성공으로 확정한다.
    let found_rpc = fake_rpc_with(vec![Act::RpcErr("nonce too low")], |req| {
        if req["method"] != "eth_getTransactionByHash" {
            return None;
        }
        let h = req["params"][0].as_str().unwrap();
        Some(Reply::Ok(json!({
            "blockHash": null,
            "blockNumber": null,
            "from": "0x1111111111111111111111111111111111111111",
            "gas": "0x5208",
            "gasPrice": "0x16",
            "maxFeePerGas": "0x16",
            "maxPriorityFeePerGas": "0x2",
            "hash": h,
            "input": "0x",
            "nonce": "0x7",
            "to": "0x2222222222222222222222222222222222222222",
            "transactionIndex": null,
            "value": "0x1",
            "type": "0x2",
            "accessList": [],
            "chainId": "0x14a34",
            "v": "0x0",
            "yParity": "0x0",
            "r": "0x1",
            "s": "0x1"
        })))
    })
    .await;
    let ok_hash = broadcast_via(
        &found_rpc.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| true,
    )
    .await
    .unwrap();
    assert_same_raw(&found_rpc, &ok_hash, 1);
}

#[tokio::test]
async fn get_balances_fails_closed_when_seal_is_blocked() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let _dir = crate::store::test_dir::use_temp("balance-seal-blocked");
    crate::wallet::fixture_wallet();
    crate::finance::FINANCE_GATE.set_seal_blocked(true);
    let err = get_balances("0x1111111111111111111111111111111111111111".into())
        .await
        .err()
        .unwrap();
    crate::finance::FINANCE_GATE.set_seal_blocked(false);
    assert_eq!(err, crate::seal::gate::BLOCKED);
}

#[derive(Clone, Copy, PartialEq)]
enum BalanceRpc {
    Normal,
    OtherChain,
    BadCode,
    Slow,
}

#[tokio::test]
async fn balances_use_one_batch_check_chain_and_code_and_share_concurrent_reads() {
    use crate::simulate::multicall::MULTICALL3_ADDRESS;
    use crate::simulate::tests::{is_subcall, payment_rpc, MULTICALL3_CODE};
    let _serial = crate::finance::TEST_GATE.lock().await;
    let _dir = crate::store::test_dir::use_temp("balance-batch");
    crate::wallet::fixture_wallet();
    let log = Arc::new(Mutex::new(Vec::<Value>::new()));
    let mode = Arc::new(Mutex::new(BalanceRpc::Normal));
    let (seen, current) = (log.clone(), mode.clone());
    let mut tampered = MULTICALL3_CODE.to_vec();
    tampered[42] ^= 0x01;
    let _rpc = payment_rpc(move |r| {
        if !is_subcall(r) {
            seen.lock().unwrap().push(r.clone());
        }
        let p = &r["params"];
        match (*current.lock().unwrap(), r["method"].as_str().unwrap()) {
            (BalanceRpc::OtherChain, "eth_chainId") => Some(Reply::Ok(json!("0x2105"))),
            (BalanceRpc::BadCode, "eth_getCode") if p[0] == json!(MULTICALL3_ADDRESS) => {
                Some(Reply::Ok(json!(alloy::hex::encode_prefixed(&tampered))))
            }
            (BalanceRpc::Slow, "eth_getBalance") if is_subcall(r) => Some(Reply::Delay(
                std::time::Duration::from_millis(100),
                json!("0x10000000000000000"),
            )),
            _ => None,
        }
    });
    let addr = "0x1111111111111111111111111111111111111111";
    let set = |m| *mode.lock().unwrap() = m;
    let top = || std::mem::take(&mut *log.lock().unwrap());

    let b = get_balances(addr.into()).await.unwrap();
    assert_eq!((b.eth.as_str(), b.usdc.as_str()), ("18.446744073709551616", "1.000000"));
    assert!(b.tokens.is_empty());
    assert_eq!(top().len(), 2);
    get_balances(addr.into()).await.unwrap();
    let warm = top();
    assert_eq!(warm.len(), 1);
    assert_eq!(warm[0]["method"], "eth_call");
    assert_eq!(warm[0]["params"][0]["to"], json!(MULTICALL3_ADDRESS));
    assert_eq!(warm[0]["params"][1], "latest");

    // 체인 ID 는 잔액과 같은 응답에서 대조하고, 다른 체인이면 기존 안내 문구로 막는다.
    set(BalanceRpc::OtherChain);
    let err = get_balances(addr.into()).await.err().unwrap();
    assert!(err.contains("8453") && err.contains("84532"), "{err}");
    top();

    set(BalanceRpc::BadCode);
    crate::rpc_pool::invalidate_all();
    let err = get_balances(addr.into()).await.err().unwrap();
    assert!(err.contains("MULTICALL_CODE"), "{err}");
    assert!(top().iter().all(|r| r["method"] != "eth_getBalance"));

    set(BalanceRpc::Normal);
    get_balances(addr.into()).await.unwrap();
    top();
    set(BalanceRpc::Slow);
    let read = || get_balances(addr.into());
    let all = tokio::join!(read(), read(), read(), read(), read());
    for b in [all.0, all.1, all.2, all.3, all.4] {
        assert_eq!(b.unwrap().usdc, "1.000000");
    }
    assert_eq!(top().len(), 1);
}

#[tokio::test]
async fn wrong_rpc_chain_stops_before_signing_and_submission() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc_with(vec![Act::Ok], |r| {
        (r["method"] == "eth_chainId").then(|| Reply::Ok(json!("0x1")))
    })
    .await;
    let signer = PrivateKeySigner::random();
    let result = with_pinned_chain(
        BASE_SEPOLIA.chain_id,
        broadcast_via(
            &f.server.url,
            &signer,
            native_tx(),
            "ETH",
            || Ok(()),
            |_| panic!("journal called"),
        ),
    )
    .await;
    assert!(matches!(result,Err(SendError::Failed(s)) if s.contains("CHAIN_ID")));
    assert_eq!(f.requests.lock().unwrap().len(), 1);
    assert!(f.raws.lock().unwrap().is_empty());
}

#[tokio::test]
async fn reverting_call_never_reaches_journal_or_submission() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let suffix_hex = alloy::hex::encode_prefixed(kura_shared::erc8021::kura_data_suffix());
    let f = fake_rpc_with(vec![Act::Ok], move |r| {
        (r["method"] == "eth_call" && data(r) == suffix_hex)
            .then_some(Reply::Error("execution reverted"))
    })
    .await;
    let signer = PrivateKeySigner::random();
    let result = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| panic!("journal called"),
    )
    .await;
    assert!(matches!(result,Err(SendError::Failed(s)) if s.contains("EXECUTION_FAILED")));
    assert!(f.raws.lock().unwrap().is_empty());
}

#[tokio::test]
async fn signed_transactions_match_simulated_fields_and_unsigned_oracle_bytes() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    use crate::transfer::prepare::{verify_envelope, Intent};
    use alloy::consensus::{SignableTransaction, Transaction};
    use alloy::sol_types::SolValue;
    for chain in [BASE_SEPOLIA, crate::chain::BASE_MAINNET] {
        with_pinned_chain(chain.chain_id, async {
            for token in ["ETH", "USDC"] {
                let f = fake_rpc(vec![Act::Ok]).await;
                let signer = PrivateKeySigner::random();
                let intent = Intent::parse(
                    chain,
                    signer.address(),
                    token,
                    &Address::repeat_byte(0x22).to_string(),
                    "1",
                )
                .unwrap();
                let original = intent.request(chain);
                broadcast_via(
                    &f.server.url,
                    &signer,
                    original.clone(),
                    token,
                    || Ok(()),
                    |_| true,
                )
                .await
                .unwrap();
                let raw = alloy::hex::decode(&f.raws.lock().unwrap()[0]).unwrap();
                let log = f.requests.lock().unwrap();
                let n = log.len();
                assert_eq!(log[n - 1]["method"], "eth_sendRawTransaction");
                assert_eq!(log[n - 2]["method"], "eth_getBlockByNumber");
                assert_eq!(log[n - 2]["params"][0], "0x2a");
                let call = log
                    .iter()
                    .find(|r| {
                        r["method"] == "eth_call"
                            && r["params"][0]["from"] == json!(signer.address())
                    })
                    .unwrap();
                let mut checked: TransactionRequest =
                    serde_json::from_value(call["params"][0].clone()).unwrap();
                let env = verify_envelope(&raw, &checked, chain, intent).unwrap();
                assert_eq!(env.chain_id(), Some(chain.chain_id));
                assert_eq!(env.to(), original.to.unwrap().to().copied());
                assert_eq!(env.value(), original.value.unwrap());
                assert_eq!(
                    env.input(),
                    &original.input.into_input().unwrap_or_default()
                );
                let decoded_suffix =
                    kura_shared::erc8021::decode_schema0_suffix(env.input()).unwrap();
                assert_eq!(
                    decoded_suffix.codes,
                    vec![kura_shared::erc8021::KURA_BUILDER_CODE]
                );
                assert_eq!(
                    decoded_suffix.suffix_len,
                    kura_shared::erc8021::KURA_DATA_SUFFIX_LEN
                );
                if token == "ETH" {
                    assert!(decoded_suffix.payload.is_empty());
                } else {
                    assert_eq!(decoded_suffix.payload.len(), 68);
                    let call = IERC20::transferCall::abi_decode_validate(decoded_suffix.payload)
                        .unwrap();
                    assert_eq!(call.to, Address::repeat_byte(0x22));
                    assert_eq!(call.amount, U256::from(1_000_000u64));
                }
                assert_eq!(env.nonce(), 7);
                let oracle = log
                    .iter()
                    .find(|r| data(r).starts_with("0x49948e0e"))
                    .unwrap();
                let bytes = alloy::hex::decode(data(oracle)).unwrap();
                let unsigned = alloy::primitives::Bytes::abi_decode(&bytes[4..]).unwrap();
                assert_eq!(
                    unsigned.as_ref(),
                    env.as_eip1559().unwrap().tx().encoded_for_signing()
                );
                checked.value = Some(U256::MAX);
                assert!(verify_envelope(&raw, &checked, chain, intent).is_err());
            }
        })
        .await;
    }
}

#[test]
fn reject_unapproved_fields_and_noncanonical_calldata() {
    use crate::transfer::prepare::Intent;
    let signer = Address::repeat_byte(0x11);
    let chain = BASE_SEPOLIA;
    let to = Address::repeat_byte(0x33);
    let intent = Intent::parse(chain, signer, "USDC", &to.to_string(), "1").unwrap();
    let tx = intent.request(chain);
    let read = |tx| Intent::read(chain, signer, Asset::Usdc, tx);
    assert_eq!(read(tx.clone()).unwrap(), intent);
    for modified in [
        tx.clone().with_from(to),
        tx.clone().with_chain_id(1),
        tx.clone().with_to(to),
        tx.clone().with_value(U256::ONE),
        tx.clone().with_nonce(1),
        tx.clone().with_gas_limit(21000),
        TransactionRequest {
            authorization_list: Some(vec![]),
            ..tx.clone()
        },
    ] {
        assert!(read(modified).is_err());
    }
    let data = tx.input.input().unwrap().to_vec();
    let bare_usdc = data[..68].to_vec();
    let suffix = kura_shared::erc8021::kura_data_suffix();
    let foreign_suffix = kura_shared::erc8021::encode_schema0(&["other_app"]).unwrap();
    let multi_suffix =
        kura_shared::erc8021::encode_schema0(&[kura_shared::erc8021::KURA_BUILDER_CODE, "extra"])
            .unwrap();
    let mut wrong_selector = data.clone();
    wrong_selector[0] ^= 1;
    let mut bad_padding = data.clone();
    bad_padding[4] = 1;
    for bad in [
        wrong_selector,
        bad_padding,
        bare_usdc.clone(),
        data[..67].to_vec(),
        [bare_usdc.as_slice(), &[0x00]].concat(),
        [bare_usdc.as_slice(), &[0x00], suffix].concat(),
        [bare_usdc.as_slice(), foreign_suffix.as_slice()].concat(),
        [bare_usdc.as_slice(), multi_suffix.as_slice()].concat(),
        [data.as_slice(), &[0x00]].concat(),
        [data.as_slice(), suffix].concat(),
    ] {
        assert!(crate::transfer::prepare::decode_transfer(&bad).is_err());
        assert!(read(tx.clone().with_input(bad)).is_err());
    }
    let eth_bare = TransactionRequest::default()
        .with_to(to)
        .with_value(U256::from(1u64));
    for bad_eth in [
        eth_bare.clone(),
        eth_bare.clone().with_input(Vec::<u8>::new()),
        eth_bare.clone().with_input(vec![1]),
        eth_bare.clone().with_input(foreign_suffix),
        eth_bare.clone().with_input(multi_suffix),
        eth_bare.clone().with_input([&[0x01][..], suffix].concat()),
        eth_bare.clone().with_input([suffix, &[0x00][..]].concat()),
        eth_bare.clone().with_input([suffix, suffix].concat()),
    ] {
        assert!(Intent::read(chain, signer, Asset::Eth, bad_eth).is_err());
    }
    assert!(Intent::parse(chain, signer, "USDC", &to.to_string(), "0.0000001").is_err());
}

#[tokio::test]
async fn verify_envelope_rejects_missing_foreign_and_trailing_calldata() {
    use crate::transfer::prepare::{verify_envelope, Intent};
    use alloy::network::{eip2718::Encodable2718, EthereumWallet, NetworkTransactionBuilder};

    let signer = PrivateKeySigner::random();
    let wallet = EthereumWallet::from(signer.clone());
    let chain = BASE_SEPOLIA;
    let to = Address::repeat_byte(0x33);
    let suffix = kura_shared::erc8021::kura_data_suffix();
    let foreign = kura_shared::erc8021::encode_schema0(&["other_app"]).unwrap();
    let multi =
        kura_shared::erc8021::encode_schema0(&[kura_shared::erc8021::KURA_BUILDER_CODE, "other"])
            .unwrap();

    let finalize = |mut tx: TransactionRequest| {
        tx.nonce = Some(7);
        tx.gas = Some(60_000);
        tx.max_fee_per_gas = Some(100);
        tx.max_priority_fee_per_gas = Some(2);
        tx
    };

    let sign_raw = |tx: TransactionRequest| {
        let wallet = wallet.clone();
        async move { tx.build(&wallet).await.unwrap().encoded_2718() }
    };

    let intent_of =
        |token| Intent::parse(chain, signer.address(), token, &to.to_string(), "1").unwrap();
    let (eth, usdc) = (intent_of("ETH"), intent_of("USDC"));
    let valid_eth = finalize(eth.request(chain));
    let raw_eth = sign_raw(valid_eth.clone()).await;
    assert!(verify_envelope(&raw_eth, &valid_eth, chain, eth).is_ok());
    // 형식이 올바른 거래라도 검사한 의도와 자산이 다르면 거부한다.
    assert!(verify_envelope(&raw_eth, &valid_eth, chain, usdc).is_err());

    let valid_usdc = finalize(usdc.request(chain));
    let raw_usdc = sign_raw(valid_usdc.clone()).await;
    assert!(verify_envelope(&raw_usdc, &valid_usdc, chain, usdc).is_ok());
    assert!(verify_envelope(&raw_usdc, &valid_usdc, chain, eth).is_err());

    let bare_usdc = IERC20::transferCall {
        to,
        amount: U256::from(1_000_000u64),
    }
    .abi_encode();

    // 서명이 일치하더라도 suffix 누락·외부 코드·임의 바이트·비인가 필드가 섞이면 fail-closed 차단한다.
    let mut bad_requests = vec![
        valid_eth.clone().with_input(Vec::<u8>::new()),
        valid_eth.clone().with_input(vec![0xaa]),
        valid_eth.clone().with_input(foreign.clone()),
        valid_eth.clone().with_input(multi.clone()),
        valid_eth.clone().with_input([&[0x01][..], suffix].concat()),
        valid_eth.clone().with_input([suffix, &[0x00][..]].concat()),
        valid_eth.clone().with_input([suffix, suffix].concat()),
        valid_usdc.clone().with_input(bare_usdc.clone()),
        valid_usdc
            .clone()
            .with_input([bare_usdc.as_slice(), foreign.as_slice()].concat()),
        valid_usdc
            .clone()
            .with_input([bare_usdc.as_slice(), multi.as_slice()].concat()),
        valid_usdc
            .clone()
            .with_input([bare_usdc.as_slice(), &[0x00], suffix].concat()),
        valid_usdc
            .clone()
            .with_input([bare_usdc.as_slice(), suffix, &[0x00]].concat()),
        valid_usdc
            .clone()
            .with_input([bare_usdc.as_slice(), suffix, suffix].concat()),
        TransactionRequest {
            access_list: Some(alloy::rpc::types::AccessList(vec![
                alloy::rpc::types::AccessListItem {
                    address: to,
                    storage_keys: vec![],
                },
            ])),
            ..valid_eth.clone()
        },
        TransactionRequest {
            to: Some(alloy::primitives::TxKind::Create),
            ..valid_eth.clone()
        },
    ];
    for bad in bad_requests.drain(..) {
        let raw = sign_raw(bad.clone()).await;
        for intent in [eth, usdc] {
            assert!(verify_envelope(&raw, &bad, chain, intent).is_err());
        }
    }

    // input과 data에 서로 다른 calldata가 동시에 들어 있으면 거부한다.
    let mut dual = valid_eth.clone();
    dual.input.data = Some(vec![0x01].into());
    assert!(verify_envelope(&raw_eth, &dual, chain, eth).is_err());
}

// 정상 제출은 1회 전송으로 성공한다.
#[tokio::test]
async fn plain_success_sends_once() {
    let _serial = crate::finance::TEST_GATE.lock().await;
    let f = fake_rpc(vec![Act::Ok]).await;
    let signer = PrivateKeySigner::random();
    let hash = broadcast_via(
        &f.server.url,
        &signer,
        native_tx(),
        "ETH",
        || Ok(()),
        |_| true,
    )
    .await
    .unwrap();
    assert_same_raw(&f, &hash, 1);
}

// 잔액 0 계정의 실제 RPC 호출에서 USDC revert 와 ETH 가스 부족 모두 확실한 실패로 판정된다.
#[tokio::test]
#[ignore = "네트워크 필요 — Base Sepolia RPC (잔액 0 키, 돈 안 듦)"]
async fn broadcast_from_an_empty_key_is_a_definite_failure() {
    let signer = PrivateKeySigner::random();
    let to = Address::from([0x11u8; 20]);
    with_pinned_chain(BASE_SEPOLIA.chain_id, async {
        // USDC 0.01: 가스 추정 단계 revert.
        let tx = TransactionRequest::default()
            .with_to(BASE_SEPOLIA.usdc_address)
            .with_input(kura_shared::erc8021::append_kura_suffix(
                &IERC20::transferCall {
                    to,
                    amount: U256::from(10_000u64),
                }
                .abi_encode(),
            ));
        match broadcast_via(
            BASE_SEPOLIA.default_rpc,
            &signer,
            tx,
            "USDC",
            || Ok(()),
            |_| true,
        )
        .await
        {
            Err(SendError::Failed(m)) => println!("① Failed: {m}"),
            other => panic!("① 확실한 실패여야 한다: {other:?}"),
        }
        // 0 ETH 네이티브: 서명·제출 단계 가스 부족 거절.
        let tx = TransactionRequest::default()
            .with_to(to)
            .with_value(U256::ZERO)
            .with_input(kura_shared::erc8021::kura_data_suffix().to_vec());
        match broadcast_via(
            BASE_SEPOLIA.default_rpc,
            &signer,
            tx,
            "ETH",
            || Ok(()),
            |_| true,
        )
        .await
        {
            Err(SendError::Failed(m)) => println!("② Failed: {m}"),
            other => panic!("② 확실한 실패여야 한다: {other:?}"),
        }
    })
    .await;
}

// 가스 부족 안내 문구에 ETH 가 포함된다.
#[test]
fn insufficient_gas_names_the_gas_token() {
    let raw = "insufficient funds for gas * price + value: have 0 want 1";
    let base = humanize_chain_error(raw, "USDC");
    assert!(base.contains("ETH"), "{base}");
}

// 불명 안내 문구에 tx 해시와 재전송 주의 문구가 포함된다.
#[test]
fn unknown_message_carries_hash_and_warning() {
    let m = unknown_send_message("0xabc", "제출 응답 시간 초과");
    assert!(m.contains("0xabc") && m.contains("다시 보내기 전에"), "{m}");
}

// ManualSendError 직렬화 형식이 unknownHash 유무로 불명과 실패를 구분한다.
#[test]
fn manual_send_error_shape_splits_unknown_from_failed() {
    let unknown = ManualSendError::from(SendError::Unknown {
        hash: "0xabc".into(),
        msg: "m".into(),
    });
    assert_eq!(
        serde_json::to_value(&unknown).unwrap(),
        serde_json::json!({ "msg": "m", "unknownHash": "0xabc" })
    );
    let failed = ManualSendError::from(SendError::Failed("f".into()));
    assert_eq!(
        serde_json::to_value(&failed).unwrap(),
        serde_json::json!({ "msg": "f", "unknownHash": null })
    );
    let early = ManualSendError::from("잠김".to_string());
    assert_eq!(
        serde_json::to_value(&early).unwrap()["unknownHash"],
        serde_json::Value::Null
    );
}

// USDC 6 decimals 금액 파싱을 검증한다.
#[test]
fn usdc_amount_parses_with_6_decimals() {
    let v: U256 = parse_usdc_nonneg("1.5", 6).unwrap();
    assert_eq!(v, U256::from(1_500_000u64));
}

// 체인 에러 문구 매핑과 토큰 문맥 구분, hex data 제거를 검증한다.
#[test]
fn humanize_maps_common_chain_errors() {
    let raw = "server returned an error response: error code 3: execution reverted: \
               ERC20: transfer amount exceeds balance, data: \"0x08c379a0...\"";
    assert_eq!(
        humanize_chain_error(raw, "USDC"),
        "USDC 잔액이 부족합니다. 충전 후 다시 시도하십시오."
    );
    assert!(
        humanize_chain_error("insufficient funds for gas * price + value", "ETH")
            .starts_with("ETH가 부족합니다")
    );
    assert_eq!(
        humanize_chain_error("transaction cost exceeds balance", "ETH"),
        "ETH 잔액이 부족합니다. 충전 후 다시 시도하십시오."
    );
    assert_eq!(
        humanize_chain_error(raw, "DAI"),
        "DAI 잔액이 부족합니다. 충전 후 다시 시도하십시오."
    );
    let other = "execution reverted: Pausable: paused, data: \"0xdeadbeef\"";
    assert_eq!(
        humanize_chain_error(other, "USDC"),
        "전송이 체인에서 거부되었습니다."
    );
    assert_eq!(
        humanize_chain_error("server returned an error response: nonce too low", "ETH"),
        "전송이 체인에서 거부되었습니다."
    );
}

// 실제 Base Sepolia 공개 RPC 잔액 조회(네트워크 필요).
#[tokio::test]
#[ignore = "네트워크 필요 (Base Sepolia 공개 RPC)"]
async fn live_balance_query() {
    let b = get_balances("0x8b7ba5077d261739f5FeBB31B10167671e590161".into())
        .await
        .expect("잔액 조회 성공");
    println!("ETH = {}  USDC = {}", b.eth, b.usdc);
    assert!(b.eth.parse::<f64>().is_ok());
    assert!(b.usdc.parse::<f64>().is_ok());
}
