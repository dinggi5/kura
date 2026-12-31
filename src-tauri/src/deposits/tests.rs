// 온체인 입금 로그 변환·중복 병합·소유자 보관/복원·ETH 이분 탐색·오류 판별 단위 테스트.

use super::rpc::{is_rate_limited, verify_eth_receipt, DirectIn, CALL_GAP};
use super::storage::{fmt_amount, merge_deposits, TRANSFER_TOPIC};
use super::*;
use crate::policy;
use crate::store::data_dir;
use alloy::primitives::{address, Bytes, LogData, B256, U256};
use alloy::providers::ProviderBuilder;
use alloy::rpc::types::Log;

fn me() -> Address {
    address!("0x1111111111111111111111111111111111111111")
}
fn other() -> Address {
    address!("0x2222222222222222222222222222222222222222")
}

fn transfer_log(from: Address, to: Address, value: u64, tx: u8, idx: u64) -> Log {
    let inner = alloy::primitives::Log {
        address: crate::chain::BASE_MAINNET.usdc_address,
        data: LogData::new_unchecked(
            vec![TRANSFER_TOPIC, from.into_word(), to.into_word()],
            Bytes::from(U256::from(value).to_be_bytes::<32>().to_vec()),
        ),
    };
    Log {
        inner,
        block_number: Some(10),
        transaction_hash: Some(B256::repeat_byte(tx)),
        log_index: Some(idx),
        ..Default::default()
    }
}

// 본인 수신 Transfer만 변환하고 0 금액·자가 전송·타인 전송을 제외한다.
#[test]
fn log_to_deposit_filters_and_scales() {
    let d = deposit_from_log(&transfer_log(other(), me(), 1_500_000, 1, 0), me(), 6, 7).unwrap();
    assert_eq!(d.amount, "1.5");
    assert_eq!(d.from, other().to_checksum(None));
    assert_eq!(d.ts, 7);
    assert_eq!(d.block, 10);
    assert!(deposit_from_log(&transfer_log(other(), me(), 0, 3, 0), me(), 6, 0).is_none());
    assert!(deposit_from_log(&transfer_log(me(), me(), 5, 4, 0), me(), 6, 0).is_none());
    assert!(deposit_from_log(&transfer_log(other(), other(), 5, 5, 0), me(), 6, 0).is_none());
    // 동일 트랜잭션의 서로 다른 로그 인덱스는 별도 키를 갖는다.
    let a = deposit_from_log(&transfer_log(other(), me(), 5, 6, 0), me(), 6, 0).unwrap();
    let b = deposit_from_log(&transfer_log(other(), me(), 5, 6, 1), me(), 6, 0).unwrap();
    assert_ne!(a.key, b.key);
}

fn dep(key: &str, ts: u64) -> Deposit {
    Deposit {
        ts,
        token: "USDC".into(),
        from: String::new(),
        amount: "1".into(),
        tx: String::new(),
        block: ts,
        key: key.into(),
    }
}

// 중복 키 제거, 최신순 정렬, 대량 병합 보존을 검증한다.
#[test]
fn merge_dedupes_sorts_and_keeps_all() {
    let (list, n) = merge_deposits(
        vec![dep("a", 5)],
        vec![dep("a", 5), dep("b", 9), dep("c", 1)],
    );
    assert_eq!(n, 2);
    assert_eq!(
        list.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(),
        ["b", "a", "c"]
    );
    let (again, n2) = merge_deposits(list.clone(), vec![dep("b", 9)]);
    assert_eq!(n2, 0);
    assert_eq!(again, list);
    let many: Vec<Deposit> = (0..6_000).map(|i| dep(&format!("k{i}"), i)).collect();
    let (all, n3) = merge_deposits(list, many);
    assert_eq!((all.len(), n3), (6_003, 6_000));
}

// 손상된 파일 덮어쓰기 거부 및 주소 전환 시 보관·복원·병합을 검증한다.
#[test]
fn store_found_refuses_broken_and_sets_aside_foreign() {
    let dir = std::env::temp_dir().join(format!("kura-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dp = dir.join("deposits-8453.json");
    assert_eq!(store_found(&dp, "0xMe", vec![dep("a", 1)]).unwrap(), 1);
    assert_eq!(
        store_found(&dp, "0xMe", vec![dep("a", 1), dep("b", 2)]).unwrap(),
        1
    );
    assert_eq!(policy::deposits_of(&dp, "0xme").len(), 2);

    std::fs::write(&dp, "{ 깨짐").unwrap();
    assert!(store_found(&dp, "0xMe", vec![dep("c", 3)]).is_err());
    assert_eq!(std::fs::read_to_string(&dp).unwrap(), "{ 깨짐");

    let foreign = policy::DepositLog {
        address: "0xOld".into(),
        items: vec![dep("old", 1)],
    };
    std::fs::write(&dp, serde_json::to_string(&foreign).unwrap()).unwrap();
    assert_eq!(store_found(&dp, "0xMe", vec![dep("c", 3)]).unwrap(), 1);
    assert_eq!(policy::deposits_of(&dp, "0xMe").len(), 1);
    let aside = dir.join("deposits-8453.0xold.json");
    assert_eq!(policy::deposits_of(&aside, "0xOld").len(), 1);

    // A→B→A→B 전환 시 기존 보관분 복원 및 병합 보존.
    assert_eq!(
        store_found(&dp, "0xOld", vec![dep("new-old", 4)]).unwrap(),
        1
    );
    let back: Vec<_> = policy::deposits_of(&dp, "0xOld")
        .into_iter()
        .map(|d| d.key)
        .collect();
    assert_eq!(back, ["new-old", "old"]);
    assert!(!aside.exists());
    let me_aside = dir.join("deposits-8453.0xme.json");
    assert_eq!(policy::deposits_of(&me_aside, "0xMe").len(), 1);
    std::fs::write(&aside, serde_json::to_string(&foreign).unwrap()).unwrap();
    assert_eq!(claim_owner(&dp, "0xMe").unwrap().len(), 1);
    let kept: Vec<_> = policy::deposits_of(&aside, "0xOld")
        .into_iter()
        .map(|d| d.key)
        .collect();
    assert_eq!(kept, ["new-old", "old"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn amounts_trim_trailing_zeros() {
    assert_eq!(fmt_amount(U256::from(2_000_000u64), 6), "2");
    assert_eq!(fmt_amount(U256::from(1u64), 6), "0.000001");
    assert_eq!(fmt_amount(U256::from(10u64).pow(U256::from(18)), 18), "1");
}

/// 테스트용 모의 체인(블록별 논스 변화, 직접 입금, 내부 입금, 지출).
struct FakeChain {
    events: HashMap<u64, (u64, Vec<DirectIn>, u64, u64)>,
    calls: usize,
}

impl FakeChain {
    fn at(&self, n: u64) -> (U256, u64) {
        let mut bal: i128 = 1_000_000;
        let mut nonce = 0;
        for (b, (dn, direct, internal, spent)) in &self.events {
            if *b <= n {
                nonce += dn;
                bal += direct
                    .iter()
                    .map(|d| d.value.to::<u64>() as i128)
                    .sum::<i128>();
                bal += *internal as i128;
                bal -= *spent as i128;
            }
        }
        (U256::from(bal as u128), nonce)
    }
}

impl EthView for FakeChain {
    async fn state(&mut self, n: u64) -> Result<(U256, u64), String> {
        self.calls += 1;
        Ok(self.at(n))
    }
    async fn direct_in(&mut self, n: u64) -> Result<(u64, Vec<DirectIn>), String> {
        self.calls += 1;
        Ok((
            n * 2,
            self.events.get(&n).map(|e| e.1.clone()).unwrap_or_default(),
        ))
    }
}

fn din(tx: &str, v: u64) -> DirectIn {
    DirectIn {
        tx: tx.into(),
        from: other(),
        value: U256::from(v),
    }
}

// ETH 이분 탐색이 직접·내부 입금을 찾고 지출을 제외하는지 검증한다.
#[tokio::test]
async fn eth_bisection_finds_direct_internal_and_ignores_spends() {
    let mut events = HashMap::new();
    events.insert(100, (0, vec![din("0xaa", 500)], 0, 0));
    events.insert(250, (1, vec![], 0, 300));
    events.insert(400, (0, vec![din("0xbb", 300)], 0, 0));
    events.insert(777, (0, vec![], 42, 0));
    let mut fake = FakeChain { events, calls: 0 };
    let (sa, sb) = (fake.at(0), fake.at(1000));
    let mut got = eth_deposits_between(&mut fake, 0, sa, 1000, sb)
        .await
        .unwrap();
    got.sort_by_key(|d| d.block);
    let summary: Vec<_> = got
        .iter()
        .map(|d| (d.block, d.tx.as_str(), d.amount.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            (100, "0xaa", "0.0000000000000005"),
            (400, "0xbb", "0.0000000000000003"),
            (777, "", "0.000000000000000042"),
        ]
    );
    assert_eq!(got[0].ts, 200);
    assert!(got[2].from.is_empty());
}

// 지출과 입금이 상쇄돼 양 끝 잔액이 같아도 논스가 다르면 입금을 탐지한다.
#[tokio::test]
async fn eth_bisection_sees_deposit_hidden_by_equal_spend() {
    let mut events = HashMap::new();
    events.insert(250, (1, vec![], 0, 300));
    events.insert(400, (0, vec![din("0xcc", 300)], 0, 0));
    let mut fake = FakeChain { events, calls: 0 };
    let (sa, sb) = (fake.at(0), fake.at(1000));
    assert_eq!(sa.0, sb.0);
    let got = eth_deposits_between(&mut fake, 0, sa, 1000, sb)
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].tx, "0xcc");
}

// 변화 없는 구간은 추가 RPC 조회 없이 즉시 건너뛴다.
#[tokio::test]
async fn eth_bisection_skips_quiet_span_cheaply() {
    let mut fake = FakeChain {
        events: HashMap::new(),
        calls: 0,
    };
    let s = fake.at(0);
    let got = eth_deposits_between(&mut fake, 0, s, 43_200, s)
        .await
        .unwrap();
    assert!(got.is_empty());
    assert_eq!(fake.calls, 0);
}

async fn live(url: &str, me: Address) -> Rpc<impl Provider> {
    Rpc {
        provider: ProviderBuilder::new().connect(url).await.unwrap(),
        me,
        chain_id: 0,
        policy_epoch: crate::finance::FINANCE_GATE.policy_epoch(),
        gap: CALL_GAP,
        calm: 0,
        last_call: None,
        block_ts: HashMap::new(),
        states: HashMap::new(),
    }
}

/// Base 메인넷 실데이터 대조 테스트(네트워크 필요, `cargo test deposits_live -- --ignored`).
#[tokio::test]
#[ignore]
async fn deposits_live_matches_real_chains() {
    // 논스 변화 없는 주소의 단일 직접 ETH 입금.
    let quiet = address!("0x3e578d1b67ed1cca5e827db5aaf8fb4b1c39c7f3");
    let mut r = live("https://mainnet.base.org", quiet).await;
    let (a, b) = (51_770_619 - 2_000, 51_770_619 + 2_000);
    let (sa, sb) = (r.state(a).await.unwrap(), r.state(b).await.unwrap());
    let got = eth_deposits_between(&mut r, a, sa, b, sb).await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].block, 51_770_619);
    assert_eq!(
        got[0].tx,
        "0x7c69a26bd0e1eec16ee0173b7308aa65d0618660116d38eed1422b7cc5df5e45"
    );
    assert_eq!(got[0].amount, "0.0220587");

    // 입금 후 다수 출금이 섞인 주소의 직접 ETH 입금.
    let busy = address!("0x61c1f53ff754a437ce3fd2153ad5faa28dca4f96");
    let mut r = live("https://mainnet.base.org", busy).await;
    let (a, b) = (51_770_620 - 2_000, 51_770_620 + 2_000);
    let (sa, sb) = (r.state(a).await.unwrap(), r.state(b).await.unwrap());
    assert_ne!(sa.1, sb.1);
    let got = eth_deposits_between(&mut r, a, sa, b, sb).await.unwrap();
    let hit: Vec<_> = got.iter().filter(|d| d.block == 51_770_620).collect();
    assert_eq!(hit.len(), 1, "{got:?}");
    assert_eq!(
        hit[0].tx,
        "0xb420222f559c9639fdd19ad1accf7a118b99af18871df234b7fa1e60a151fbaa"
    );
    assert_eq!(hit[0].amount, "0.00057697247943057");
}

/// `scan_with` 종단 간 라이브 테스트(임시 HOME 사용, `cargo test deposits_scan_live -- --ignored --test-threads=1`).
#[tokio::test]
#[ignore]
async fn deposits_scan_live_end_to_end() {
    let home = std::env::temp_dir().join(format!("kura-dep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("KURA_TEST_HOME", &home);
    assert!(data_dir().unwrap().starts_with(&home));

    use crate::chain::BASE_MAINNET;
    let cases = [(
        BASE_MAINNET,
        "0x3e578d1b67ed1cca5e827db5aaf8fb4b1c39c7f3",
        "0x7c69a26b",
        "0.0220587",
        "ETH",
    )];
    for (chain, addr, tx, amount, token) in cases {
        let dp = deposits_path(chain.chain_id, 0).unwrap();
        let find = || -> Option<Deposit> {
            policy::deposits_of(&dp, addr)
                .into_iter()
                .find(|d| d.tx.starts_with(tx))
        };
        let mut ticks = 0;
        while find().is_none() {
            ticks += 1;
            assert!(ticks <= 40, "{} 에서 {tx} 를 못 찾았다", chain.chain_id);
            let r = with_pinned_chain(
                chain.chain_id,
                scan_with(
                    chain,
                    0,
                    addr.into(),
                    chain.default_rpc.into(),
                    crate::finance::FINANCE_GATE.policy_epoch(),
                ),
            )
            .await;
            eprintln!("[{}] tick {ticks}: {r:?}", chain.chain_id);
        }
        let d = find().unwrap();
        assert_eq!((d.amount.as_str(), d.token.as_str()), (amount, token));
        let sp = scan_path(chain.chain_id, 0).unwrap();
        let mut st: ScanState = read_json(&sp);
        eprintln!(
            "[{}] floor {} logs {:?} eth {:?}",
            chain.chain_id, st.floor, st.logs, st.eth
        );
        assert!(st.floor < d.block);
        // 커서를 되감아 재스캔해도 중복 기록되지 않는지 확인한다.
        let before = policy::deposits_of(&dp, addr).len();
        st.logs.low = st.logs.low.max(d.block + 5);
        st.eth.low = st.eth.low.max(d.block + 5);
        write_json(sp.clone(), &st).unwrap();
        for n in 1..=6 {
            let r = with_pinned_chain(
                chain.chain_id,
                scan_with(
                    chain,
                    0,
                    addr.into(),
                    chain.default_rpc.into(),
                    crate::finance::FINANCE_GATE.policy_epoch(),
                ),
            )
            .await;
            let again: ScanState = read_json(&sp);
            eprintln!(
                "[{}] rerun {n}: {r:?} logs {:?} eth {:?}",
                chain.chain_id, again.logs, again.eth
            );
            if again.logs.low < d.block && again.eth.low < d.block {
                break;
            }
            assert!(n < 6, "되감은 구간을 다시 안 봤다");
        }
        let after = policy::deposits_of(&dp, addr);
        assert!(
            after.iter().filter(|d| d.tx.starts_with(tx)).count() == 1,
            "같은 입금이 두 번 적혔다"
        );
        assert_eq!(after.len(), before);
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn range_errors_are_recognized() {
    assert!(is_range_error("eth_getLogs is limited to a 2,000 range"));
    assert!(is_range_error("requested range too large"));
    assert!(!is_range_error("connection refused"));
    assert!(!is_range_error("rate limit exceeded"));
    assert!(is_rate_limited(
        r#"HTTP error 429 with body: {"jsonrpc":"2.0","id":10,"error":{"code":-32005,"message":"rate limit exceeded"}}"#
    ));
    assert!(!is_rate_limited("requested range too large"));
}

#[test]
fn eth_deposit_receipt_requires_matching_transaction_hash() {
    let expected = B256::repeat_byte(0xab);
    let other = B256::repeat_byte(0xcd);
    assert_eq!(
        verify_eth_receipt(
            expected,
            &serde_json::json!({"transactionHash": expected.to_string(), "status": "0x1"})
        ),
        Ok(true)
    );
    assert_eq!(
        verify_eth_receipt(
            expected,
            &serde_json::json!({"transactionHash": expected.to_string(), "status": "0x0"})
        ),
        Ok(false)
    );
    for bad in [
        serde_json::json!({"status": "0x1"}),
        serde_json::json!({"transactionHash": "0x1234", "status": "0x1"}),
        serde_json::json!({"transactionHash": other.to_string(), "status": "0x1"}),
        serde_json::json!({"transactionHash": other.to_string(), "status": "0x0"}),
        serde_json::json!({"transactionHash": expected.to_string()}),
        serde_json::Value::Null,
    ] {
        assert!(verify_eth_receipt(expected, &bad).is_err(), "{bad}");
    }
}

#[test]
fn deposit_scan_aborts_when_policy_epoch_advances_after_recovery() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let epoch = crate::finance::FINANCE_GATE.policy_epoch();
    assert!(check_scan(epoch).is_ok());
    crate::finance::FINANCE_GATE.set_seal_blocked(true);
    assert_eq!(check_scan(epoch).unwrap_err(), crate::seal::gate::BLOCKED);
    // 차단 후 복구가 끝나 seal_blocked가 false로 돌아와도 이전 정책 세대의 스캔은 중단된다.
    crate::finance::FINANCE_GATE.set_seal_blocked(false);
    assert_eq!(check_scan(epoch).unwrap_err(), crate::seal::gate::BLOCKED);
    assert!(check_scan(crate::finance::FINANCE_GATE.policy_epoch()).is_ok());
}
