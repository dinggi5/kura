// RPC 커넥션 재사용·무효화와 같은 조회 합치기를 실제 루프백 HTTP 서버로 검증한다.
use super::*;
use crate::finance::{FINANCE_GATE, TEST_GATE};
use crate::store::test_dir;
use alloy::providers::Provider;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU16, AtomicUsize};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const DROP: u16 = 0;
const RPC_ERROR: u16 = 1;
const OK: u16 = 200;
const CHAIN: u64 = 84_532;

struct KeepAlive {
    url: String,
    accepts: Arc<AtomicUsize>,
    mode: Arc<AtomicU16>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for KeepAlive {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// 요청마다 연결을 닫지 않는 HTTP/1.1 서버. 받아들인 TCP 연결 수를 센다.
async fn keep_alive() -> KeepAlive {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let accepts = Arc::new(AtomicUsize::new(0));
    let mode = Arc::new(AtomicU16::new(OK));
    let (count, shared) = (accepts.clone(), mode.clone());
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let mode = shared.clone();
            tokio::spawn(async move {
                loop {
                    let mut header = vec![];
                    while !header.ends_with(b"\r\n\r\n") {
                        let Ok(b) = stream.read_u8().await else {
                            return;
                        };
                        header.push(b);
                    }
                    let len: usize = String::from_utf8_lossy(&header)
                        .to_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
                        .unwrap_or(0);
                    let mut body = vec![0; len];
                    if stream.read_exact(&mut body).await.is_err() {
                        return;
                    }
                    let req: Value = serde_json::from_slice(&body).unwrap();
                    let id = &req["id"];
                    let (status, data) = match mode.load(Ordering::SeqCst) {
                        DROP => return,
                        RPC_ERROR => (
                            200,
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"nope"}}),
                        ),
                        OK => (
                            200,
                            json!({"jsonrpc":"2.0","id":id,"result":format!("{CHAIN:#x}")}),
                        ),
                        status => (status, json!({})),
                    };
                    let data = data.to_string();
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{data}",
                        data.len()
                    );
                    if stream.write_all(reply.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    KeepAlive {
        url,
        accepts,
        mode,
        task,
    }
}

async fn chain_id(url: &str, epoch: u64) -> TransportResult<u64> {
    provider(url, epoch).unwrap().get_chain_id().await
}

fn scoped_pools() -> usize {
    let dir = test_dir::get();
    state().pools.keys().filter(|k| k.test_dir == dir).count()
}

#[tokio::test]
async fn sequential_requests_reuse_one_keep_alive_connection() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("pool-keepalive");
    let server = keep_alive().await;
    let epoch = FINANCE_GATE.policy_epoch();
    for _ in 0..5 {
        assert_eq!(chain_id(&server.url, epoch).await.unwrap(), CHAIN);
    }
    assert_eq!(server.accepts.load(Ordering::SeqCst), 1);
    assert_eq!(scoped_pools(), 1);
}

#[tokio::test]
async fn each_url_gets_its_own_connection_and_verification_slot() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("pool-urls");
    let server = keep_alive().await;
    let epoch = FINANCE_GATE.policy_epoch();
    let (a, b) = (format!("{}/a", server.url), format!("{}/b", server.url));
    for _ in 0..3 {
        chain_id(&a, epoch).await.unwrap();
        chain_id(&b, epoch).await.unwrap();
    }
    assert_eq!(server.accepts.load(Ordering::SeqCst), 2);
    assert_eq!(scoped_pools(), 2);

    mark_multicall_verified(&a, CHAIN, epoch);
    assert!(is_multicall_verified(&a, CHAIN, epoch));
    assert!(!is_multicall_verified(&b, CHAIN, epoch));
    assert!(!is_multicall_verified(&a, 8453, epoch));
    invalidate_url(&a, epoch);
    assert!(!is_multicall_verified(&a, CHAIN, epoch));
    assert_eq!(scoped_pools(), 1);
}

#[tokio::test]
async fn policy_epoch_change_drops_connections_and_verification() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("pool-epoch");
    let server = keep_alive().await;
    let first = FINANCE_GATE.policy_epoch();
    chain_id(&server.url, first).await.unwrap();
    mark_multicall_verified(&server.url, CHAIN, first);

    FINANCE_GATE.set_seal_blocked(true);
    FINANCE_GATE.set_seal_blocked(false);
    let next = FINANCE_GATE.policy_epoch();
    assert_ne!(first, next);
    assert!(!is_multicall_verified(&server.url, CHAIN, first));
    // 지난 세대 요청은 새 세대 캐시를 채우지 않는다.
    mark_multicall_verified(&server.url, CHAIN, first);
    assert!(!is_multicall_verified(&server.url, CHAIN, next));

    chain_id(&server.url, next).await.unwrap();
    assert_eq!(server.accepts.load(Ordering::SeqCst), 2);
    assert!(state()
        .pools
        .keys()
        .all(|k| k.test_dir != test_dir::get() || k.policy_epoch == next));
    assert!(state()
        .verified_mc3
        .keys()
        .all(|(k, _)| k.policy_epoch != first));

    // 봉인 격리·재봉인 알림도 같은 폴더의 커넥션과 확인 결과를 모두 버린다.
    mark_multicall_verified(&server.url, CHAIN, next);
    crate::seal::gate::apply_change(crate::seal::gate::Change::Quarantine);
    crate::seal::gate::apply_change(crate::seal::gate::Change::Resealed);
    assert_eq!(scoped_pools(), 0);
    assert!(!is_multicall_verified(
        &server.url,
        CHAIN,
        FINANCE_GATE.policy_epoch()
    ));
}

#[tokio::test]
async fn fatal_transport_errors_drop_the_connection_but_rate_limits_keep_it() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("pool-fatal");
    let server = keep_alive().await;
    let epoch = FINANCE_GATE.policy_epoch();
    let accepts = || server.accepts.load(Ordering::SeqCst);
    chain_id(&server.url, epoch).await.unwrap();
    for (mode, fatal) in [(429, false), (RPC_ERROR, false), (502, true), (DROP, true)] {
        server.mode.store(mode, Ordering::SeqCst);
        let before = accepts();
        let err = chain_id(&server.url, epoch).await.unwrap_err();
        assert_eq!(is_fatal_transport_error(&err), fatal, "mode {mode}: {err}");
        if fatal {
            invalidate_url(&server.url, epoch);
        }
        server.mode.store(OK, Ordering::SeqCst);
        chain_id(&server.url, epoch).await.unwrap();
        // 치명 오류 뒤에는 새 커넥션을 열고, 속도 제한·JSON-RPC 오류 뒤에는 기존 커넥션을 그대로 쓴다.
        let reconnected = accepts() > before;
        assert_eq!(reconnected, fatal, "mode {mode}");
    }
    let http = |status| TransportErrorKind::http_error(status, String::new());
    for (status, fatal) in [
        (500, true),
        (503, true),
        (403, true),
        (408, true),
        (429, false),
        (404, false),
    ] {
        assert_eq!(is_fatal_transport_error(&http(status)), fatal, "{status}");
    }
    let custom = |msg: &'static str| TransportErrorKind::custom_str(msg);
    assert!(!is_fatal_transport_error(&custom(
        "HTTP 429 Too Many Requests"
    )));
    assert!(!is_fatal_transport_error(&custom("rate limit exceeded")));
    assert!(is_fatal_transport_error(&custom(
        "error sending request for url (http://127.0.0.1:54290/)"
    )));
}

#[test]
fn non_http_schemes_are_rejected_before_any_connection() {
    for url in [
        "ws://127.0.0.1:8546",
        "wss://rpc.example",
        "file:///etc/passwd",
        "ipc:///tmp/geth.ipc",
        "not a url",
        "",
    ] {
        let err = provider(url, 0).unwrap_err().to_string();
        assert!(err.contains("rpc"), "{url}: {err}");
    }
    assert!(provider("https://rpc.example.invalid", 0).is_ok());
}

#[tokio::test]
async fn in_flight_runs_once_for_concurrent_callers_and_keeps_no_result() {
    let flight = InFlight::<u8, u32>::new();
    let runs = AtomicUsize::new(0);
    let task = || async {
        runs.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(100)).await;
        7
    };
    let got = tokio::join!(
        flight.run(1, task),
        flight.run(1, task),
        flight.run(1, task),
        flight.run(1, task),
        flight.run(1, task),
    );
    assert_eq!(got, (7, 7, 7, 7, 7));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(flight.slots.lock().unwrap().is_empty());

    // 끝난 결과는 남기지 않으므로 다음 호출은 새로 읽는다.
    assert_eq!(flight.run(1, task).await, 7);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    // 다른 키는 합치지 않는다.
    let pair = tokio::join!(flight.run(1, task), flight.run(2, task));
    assert_eq!(pair, (7, 7));
    assert_eq!(runs.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn waiter_takes_over_when_the_leader_is_cancelled() {
    let flight = InFlight::<u8, u32>::new();
    let runs = AtomicUsize::new(0);
    let leader = flight.run(1, || async {
        runs.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(5)).await;
        1
    });
    let waiter = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        flight
            .run(1, || async {
                runs.fetch_add(1, Ordering::SeqCst);
                2
            })
            .await
    };
    let (cancelled, got) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(40), leader),
        waiter
    );
    assert!(cancelled.is_err());
    assert_eq!(got, 2);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert!(flight.slots.lock().unwrap().is_empty());
}
