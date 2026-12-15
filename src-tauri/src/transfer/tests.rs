// 온체인 송금·제출 오류 분류·멱등 재제출·체인 에러 정리 단위 테스트.

use super::broadcast::{broadcast_via, classify_send_error, unknown_send_message, SendFault};
use super::*;
use crate::chain::with_pinned_chain;
use crate::limits::parse_usdc_nonneg;
use alloy::network::TransactionBuilder;
use alloy::primitives::address;
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use alloy::sol_types::SolCall;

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

// 제출 오류가 Rejected / AlreadyKnown / Unknown 으로 정확히 분류된다.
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
        SendFault::Rejected
    );
    assert_eq!(
        classify_send_error(&resp("insufficient funds for gas * price + value")),
        SendFault::Rejected
    );
    // 중계 타임아웃·내부 오류·408 -> Unknown.
    for m in ["request timed out", "upstream request timeout", "service unavailable", "Internal error"] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Unknown, "{m}");
    }
    let internal: TransportError = RpcError::ErrorResp(
        serde_json::from_str(r#"{"code":-32603,"message":"boom"}"#).unwrap(),
    );
    assert_eq!(classify_send_error(&internal), SendFault::Unknown);
    assert_eq!(
        classify_send_error(&TransportErrorKind::http_error(408, String::new())),
        SendFault::Unknown
    );
    // 클라이언트별 중복 tx 문구 -> AlreadyKnown.
    for m in ["already known", "AlreadyKnown", "Known transaction: 0xabc"] {
        assert_eq!(
            classify_send_error(&resp(m)),
            SendFault::AlreadyKnown,
            "{m}"
        );
    }
    // "unknown transaction" 은 단어 경계 불일치 -> Rejected.
    for m in ["unknown transaction type", "Unknown transaction"] {
        assert_eq!(classify_send_error(&resp(m)), SendFault::Rejected, "{m}");
    }
    // 4xx -> Rejected, 5xx·연결 오류·빈 응답 -> Unknown.
    assert_eq!(
        classify_send_error(&TransportErrorKind::http_error(429, String::new())),
        SendFault::Rejected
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
    url: String,
    /// 수신한 raw tx(hex) 목록.
    raws: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

fn fake_rpc(script: Vec<Act>) -> FakeRpc {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let raws = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let raws2 = raws.clone();
    let mut script: std::collections::VecDeque<Act> = script.into();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut st) = stream else { continue };
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            while !buf.ends_with(b"\r\n\r\n") {
                if st.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                buf.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&buf).to_lowercase();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let mut body = vec![0u8; len];
            let _ = st.read_exact(&mut body);
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let id = req["id"].clone();
            let method = req["method"].as_str().unwrap_or("").to_string();
            let ok = |result: serde_json::Value| serde_json::json!({"jsonrpc":"2.0","id":id,"result":result});
            let reply: Option<(u16, serde_json::Value)> = match method.as_str() {
                "eth_chainId" => Some((200, ok("0x1".into()))),
                "eth_getTransactionCount" => Some((200, ok("0x7".into()))),
                "eth_estimateGas" => Some((200, ok("0x5208".into()))),
                "eth_gasPrice" | "eth_maxPriorityFeePerGas" => {
                    Some((200, ok("0x3b9aca00".into())))
                }
                "eth_feeHistory" => Some((
                    200,
                    ok(serde_json::json!({
                        "oldestBlock":"0x1","baseFeePerGas":["0x3b9aca00","0x3b9aca00"],
                        "gasUsedRatio":[0.5],"reward":[["0x3b9aca00"]]
                    })),
                )),
                "eth_getBlockByNumber" => Some((200, ok(serde_json::Value::Null))),
                // 재제출 경로를 검증하기 위해 해시 조회는 항상 null 을 반환.
                "eth_getTransactionByHash" => Some((200, ok(serde_json::Value::Null))),
                "eth_sendRawTransaction" => {
                    let raw = req["params"][0].as_str().unwrap_or("").to_string();
                    raws2.lock().unwrap().push(raw.clone());
                    match script.pop_front().unwrap_or(Act::Drop) {
                        Act::Drop => None,
                        Act::Http(code) => Some((code, serde_json::json!({}))),
                        Act::RpcErr(m) => Some((
                            200,
                            serde_json::json!({"jsonrpc":"2.0","id":id,
                                "error":{"code":-32000,"message":m}}),
                        )),
                        Act::Ok => {
                            let bytes = alloy::hex::decode(&raw).unwrap();
                            let h = alloy::primitives::keccak256(bytes).to_string();
                            Some((200, ok(h.into())))
                        }
                    }
                }
                other => Some((
                    200,
                    serde_json::json!({"jsonrpc":"2.0","id":id,
                        "error":{"code":-32601,"message":format!("fake: {other}")}}),
                )),
            };
            if let Some((code, v)) = reply {
                let b = v.to_string();
                let _ = write!(
                    st,
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                );
            }
        }
    });
    FakeRpc { url, raws }
}

fn native_tx() -> TransactionRequest {
    TransactionRequest::default()
        .with_to(Address::from([0x22u8; 20]))
        .with_value(U256::from(1u64))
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

// 첫 제출 응답 유실 후 재제출에서 already known 이면 전송 성공으로 처리한다.
#[tokio::test]
async fn lost_reply_then_already_known_is_sent() {
    let f = fake_rpc(vec![Act::Drop, Act::RpcErr("already known")]);
    let signer = PrivateKeySigner::random();
    let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
        .await
        .expect("already known 은 받힌 것이다");
    assert_same_raw(&f, &hash, 2);
}

// 채우기 완료 후 제출 직전에 긴급 잠금이 켜져 있으면 제출하지 않고 실패한다.
#[tokio::test]
async fn lock_turned_on_before_submit_sends_nothing() {
    let f = fake_rpc(vec![Act::Ok]);
    let signer = PrivateKeySigner::random();
    match broadcast_via(&f.url, &signer, native_tx(), "USDC", || true, |_| true).await {
        Err(SendError::Failed(_)) => {}
        other => panic!("확실한 실패여야 한다: {other:?}"),
    }
    assert!(f.raws.lock().unwrap().is_empty(), "제출이 나갔다");
}

// 응답이 두 번 모두 유실되면 tx 해시를 포함한 Unknown 을 반환한다.
#[tokio::test]
async fn lost_twice_is_unknown_with_the_hash() {
    let f = fake_rpc(vec![Act::Drop, Act::Drop]);
    let signer = PrivateKeySigner::random();
    let journaled = std::sync::Mutex::new(None::<String>);
    let sent = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |h| {
        *journaled.lock().unwrap() = Some(h.to_string());
        true
    })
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
    let f = fake_rpc(vec![Act::Http(502), Act::Ok]);
    let signer = PrivateKeySigner::random();
    let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
        .await
        .unwrap();
    assert_same_raw(&f, &hash, 2);
}

// 첫 제출 불명 뒤 긴급 잠금이 켜지면 재제출하지 않고 Unknown 을 반환한다.
#[tokio::test]
async fn lock_between_submits_stops_the_resubmit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn locked_after_first() -> bool {
        CALLS.fetch_add(1, Ordering::SeqCst) >= 2
    }
    let f = fake_rpc(vec![Act::Http(502), Act::Ok]);
    let signer = PrivateKeySigner::random();
    match broadcast_via(&f.url, &signer, native_tx(), "USDC", locked_after_first, |_| true).await {
        Err(SendError::Unknown { .. }) => {}
        other => panic!("불명이어야 한다: {other:?}"),
    }
    assert_eq!(f.raws.lock().unwrap().len(), 1, "재제출하면 안 된다");
}

// 내역 선기록 실패 또는 선기록 중 긴급 잠금 발생 시 제출하지 않고 실패한다.
#[tokio::test]
async fn lock_during_journal_or_journal_failure_sends_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn locked_after_journal() -> bool {
        CALLS.fetch_add(1, Ordering::SeqCst) >= 1
    }
    let f = fake_rpc(vec![Act::Ok]);
    let signer = PrivateKeySigner::random();
    let r = broadcast_via(&f.url, &signer, native_tx(), "USDC", locked_after_journal, |_| true).await;
    assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
    let r = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| false).await;
    assert!(matches!(r, Err(SendError::Failed(_))), "{r:?}");
    assert_eq!(f.raws.lock().unwrap().len(), 0, "제출하면 안 된다");
}

// 노드의 명시적 거절은 재제출 없이 즉시 실패한다.
#[tokio::test]
async fn node_rejection_is_final_and_not_resent() {
    let f = fake_rpc(vec![Act::RpcErr("nonce too low")]);
    let signer = PrivateKeySigner::random();
    match broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true).await {
        Err(SendError::Failed(_)) => {}
        other => panic!("확실한 실패여야 한다: {other:?}"),
    }
    assert_eq!(f.raws.lock().unwrap().len(), 1);
}

// RPC 가 다른 체인을 응답해도 고정된 선택 체인 ID 로 EIP-155 서명한다.
#[tokio::test]
async fn signs_for_the_selected_chain_not_the_rpcs() {
    use alloy::consensus::{Transaction, TxEnvelope};
    use alloy::network::eip2718::Decodable2718;
    let f = fake_rpc(vec![Act::Ok]);
    let signer = PrivateKeySigner::random();
    let base = crate::chain::BASE_SEPOLIA.chain_id;
    with_pinned_chain(
        base,
        broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true),
    )
    .await
    .unwrap();
    let raw = alloy::hex::decode(&f.raws.lock().unwrap()[0]).unwrap();
    let env = TxEnvelope::decode_2718(&mut raw.as_slice()).unwrap();
    assert_eq!(env.chain_id(), Some(base));
}

// 정상 제출은 1회 전송으로 성공한다.
#[tokio::test]
async fn plain_success_sends_once() {
    let f = fake_rpc(vec![Act::Ok]);
    let signer = PrivateKeySigner::random();
    let hash = broadcast_via(&f.url, &signer, native_tx(), "USDC", || false, |_| true)
        .await
        .unwrap();
    assert_same_raw(&f, &hash, 1);
}

// 잔액 0 계정의 실제 RPC 호출에서 USDC revert 와 ETH 가스 부족 모두 확실한 실패로 판정된다.
#[tokio::test]
#[ignore = "네트워크 필요 — Base Sepolia RPC (잔액 0 키, 돈 안 듦)"]
async fn broadcast_from_an_empty_key_is_a_definite_failure() {
    use crate::chain::BASE_SEPOLIA;
    let permit = crate::finance::FINANCE_GATE.try_enter(crate::finance::FinanceOp::ManualSend).unwrap();
    let signer = PrivateKeySigner::random();
    let to = Address::from([0x11u8; 20]);
    with_pinned_chain(BASE_SEPOLIA.chain_id, async {
        // USDC 0.01: 가스 추정 단계 revert.
        let tx = TransactionRequest::default()
            .with_to(BASE_SEPOLIA.usdc_address)
            .with_input(
                IERC20::transferCall {
                    to,
                    amount: U256::from(10_000u64),
                }
                .abi_encode(),
            );
        match broadcast(&permit, false, &signer, tx, &Journal::unrecorded("USDC")).await {
            Err(SendError::Failed(m)) => println!("① Failed: {m}"),
            other => panic!("① 확실한 실패여야 한다: {other:?}"),
        }
        // 0 ETH 네이티브: 서명·제출 단계 가스 부족 거절.
        let tx = TransactionRequest::default()
            .with_to(to)
            .with_value(U256::ZERO);
        match broadcast(&permit, false, &signer, tx, &Journal::unrecorded("ETH")).await {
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
    assert_eq!(serde_json::to_value(&early).unwrap()["unknownHash"], serde_json::Value::Null);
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
        "USDC 잔액이 부족해요. 충전 후 다시 시도하세요."
    );
    assert!(
        humanize_chain_error("insufficient funds for gas * price + value", "ETH")
            .starts_with("ETH가 부족해요")
    );
    assert_eq!(
        humanize_chain_error("transaction cost exceeds balance", "ETH"),
        "ETH 잔액이 부족해요. 충전 후 다시 시도하세요."
    );
    let other = "execution reverted: Pausable: paused, data: \"0xdeadbeef\"";
    assert_eq!(
        humanize_chain_error(other, "USDC"),
        "전송이 거부됐어요: Pausable: paused"
    );
    assert_eq!(
        humanize_chain_error("server returned an error response: nonce too low", "ETH"),
        "전송에 실패했어요: nonce too low"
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
