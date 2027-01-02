use super::*;
use crate::chain::{chain_file, with_pinned_chain, BASE_MAINNET, BASE_SEPOLIA};
use crate::finance::{FINANCE_GATE, TEST_GATE};
use crate::history::{get_history, HistoryEntry};
use crate::limits::parse_usdc_nonneg;
use crate::simulate::tests::{data, is_subcall, payment_rpc, Reply, Server};
use crate::simulate::{preview::preview_send, SimulationPreview, SimulationStatus};
use crate::store::test_dir;
use crate::tokens;
use crate::transfer::prepare::verify_envelope;
use alloy::network::{
    eip2718::Encodable2718, EthereumWallet, NetworkTransactionBuilder, TransactionBuilder,
};
use alloy::rpc::types::{AccessList, AccessListItem, TransactionRequest};
use alloy::sol_types::SolCall;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

const TOKEN: &str = "0x50c5725949a6f0c72e6c4a641f24049a917db0cb";
const OTHER: &str = "0x940181a94a35a4569e4529a3cdfb74e38fd98631";
const PAYEE: &str = "0x6d0d156b637f602e04ebb8da964eefd1cfa04c9a";

fn token(address: &str, symbol: &str, decimals: u8) -> Token {
    Token {
        address: address.into(),
        symbol: symbol.into(),
        decimals,
    }
}

fn word(n: U256) -> Value {
    json!(format!("{n:#066x}"))
}

fn is_call(req: &Value, selector: [u8; 4]) -> bool {
    req["method"] == "eth_call"
        && req["params"][0]["to"]
            .as_str()
            .is_some_and(|to| [TOKEN, OTHER].contains(&to.to_lowercase().as_str()))
        && data(req).starts_with(&alloy::hex::encode_prefixed(selector))
}

/// 등록 토큰 계약이 있는 체인. `change` 가 먼저 답하고 나머지는 정상 응답이다.
fn token_rpc(
    decimals: u8,
    change: impl Fn(&Value) -> Option<Reply> + Send + Sync + 'static,
) -> Server {
    payment_rpc(move |req| {
        if let Some(reply) = change(req) {
            return Some(reply);
        }
        if is_call(req, crate::tokens::IERC20Meta::decimalsCall::SELECTOR) {
            return Some(Reply::Ok(word(U256::from(decimals))));
        }
        if is_call(req, crate::tokens::IERC20Meta::symbolCall::SELECTOR) {
            let encoded = crate::tokens::IERC20Meta::symbolCall::abi_encode_returns(&"DAI".to_string());
            return Some(Reply::Ok(json!(alloy::hex::encode_prefixed(encoded))));
        }
        let code_of_token = req["method"] == "eth_getCode"
            && [TOKEN, OTHER].contains(&req["params"][0].as_str()?.to_lowercase().as_str());
        code_of_token.then(|| Reply::Ok(json!("0x6000")))
    })
}

fn never_submits(req: &Value) -> Option<Reply> {
    assert_ne!(req["method"], "eth_sendRawTransaction");
    None
}

fn scope(name: &str) -> test_dir::Guard {
    let dir = test_dir::use_temp(name);
    crate::wallet::fixture_wallet();
    dir
}

fn register(t: &Token) {
    tokens::insert(active_chain(), t.clone()).unwrap();
}

async fn preview(t: &Token, to: &str, amount: &str) -> Result<SimulationPreview, String> {
    preview_send(
        t.symbol.clone(),
        Some(t.address.clone()),
        to.into(),
        amount.into(),
        active_chain().chain_id,
        0,
        None,
    )
    .await
}

async fn blocked(t: &Token, to: &str, amount: &str) -> Option<&'static str> {
    let p = preview(t, to, amount).await.unwrap();
    assert!(p.review_id.is_none());
    p.error_code
}

async fn send(t: &Token, amount: &str, p: &SimulationPreview) -> Result<String, ManualSendError> {
    send_erc20(
        "pw".into(),
        t.address.clone(),
        PAYEE.into(),
        amount.into(),
        active_chain().chain_id,
        0,
        p.review_id.clone(),
        Some(true),
        p.fee_ceiling_wei.clone(),
    )
    .await
}

fn no_ledger(dir: &std::path::Path) {
    assert!(!dir.join(chain_file("spend")).exists());
}

#[test]
fn amounts_are_exact_at_every_scale() {
    let u = |s: &str| U256::from_str_radix(s, 10).unwrap();
    for (raw, decimals, want) in [
        ("7", 0, u("7")),
        ("007", 0, u("7")),
        ("1.5", 6, u("1500000")),
        ("1.0", 0, u("1")),
        ("1.0000000", 6, u("1000000")),
        (" 0.000001 ", 6, u("1")),
        (".5", 1, u("5")),
        ("5.", 1, u("50")),
        ("1.000000000000000001", 18, u("1000000000000000001")),
        (
            "1.000000000000000000000000000000000001",
            36,
            u("1000000000000000000000000000000000001"),
        ),
        (&U256::MAX.to_string(), 0, U256::MAX),
    ] {
        assert_eq!(parse_units_exact(raw, decimals), Some(want), "{raw}");
        assert_eq!(
            parse_units_exact(&units_text(want, decimals), decimals),
            Some(want)
        );
    }
    let over = format!("{}0", U256::MAX);
    for (raw, decimals) in [
        ("", 6),
        (" ", 6),
        (".", 6),
        ("-1", 6),
        ("+1", 6),
        ("1e3", 6),
        ("0x10", 6),
        ("1,000", 6),
        ("1_000", 6),
        ("1 0", 6),
        ("1.2.3", 6),
        ("１", 6),
        ("NaN", 6),
        ("1.1", 0),
        ("1.0000001", 6),
        ("1.00000010", 6),
        ("0.0000000000000000000000000000000000001", 36),
        (&over, 0),
        (&U256::MAX.to_string(), 1),
        (&U256::MAX.to_string(), 36),
    ] {
        assert_eq!(parse_units_exact(raw, decimals), None, "{raw}");
    }
    assert_eq!(units_text(u("1500000"), 6), "1.5");
    assert_eq!(units_text(u("1000000"), 6), "1");
    assert_eq!(units_text(u("1"), 18), "0.000000000000000001");
    assert_eq!(units_text(u("70"), 0), "70");
}

/// 문자열 요청으로는 어떤 표기로도 등록 토큰 의도를 만들 수 없다.
#[test]
fn shared_requests_cannot_name_a_registered_token() {
    let from = Address::repeat_byte(0x11);
    let t = token(TOKEN, "DAI", 18);
    for name in ["DAI", TOKEN, &t.review_key(), "erc20", "eth", "usdc", ""] {
        assert!(Intent::parse(BASE_SEPOLIA, from, name, PAYEE, "1").is_err());
    }
}

#[test]
fn intent_refuses_unsafe_contracts_and_recipients() {
    let chain = BASE_SEPOLIA;
    let from = Address::repeat_byte(0x11);
    let of = |address: &str, to: &str, amount: &str| {
        Intent::erc20(chain, from, &token(address, "DAI", 18), to, amount).map_err(|e| e.code)
    };
    assert!(of(TOKEN, PAYEE, "1").is_ok());
    assert_eq!(of(TOKEN, TOKEN, "1"), Err("TOKEN_RECIPIENT"));
    let usdc = chain.usdc_address.to_string();
    for (address, to, amount) in [
        (usdc.as_str(), PAYEE, "1"),
        (&from.to_string(), PAYEE, "1"),
        (&Address::ZERO.to_string(), PAYEE, "1"),
        (TOKEN, &from.to_string(), "1"),
        (TOKEN, &Address::ZERO.to_string(), "1"),
        (TOKEN, "0x1234", "1"),
        (TOKEN, PAYEE, "0"),
    ] {
        assert_eq!(of(address, to, amount), Err("INVALID_PAYMENT"));
    }
}

/// 서명이 올바르더라도 검사한 계약·받는 주소·금액·체인·입력과 하나라도 다르면 제출하지 않는다.
#[tokio::test]
async fn envelope_must_match_the_checked_token_transfer() {
    let signer = PrivateKeySigner::random();
    let wallet = EthereumWallet::from(signer.clone());
    let chain = BASE_SEPOLIA;
    let of = |address: &str, decimals, to: &str, amount: &str| {
        let t = token(address, "DAI", decimals);
        Intent::erc20(chain, signer.address(), &t, to, amount).unwrap()
    };
    let intent = of(TOKEN, 18, PAYEE, "1");
    let fill = |mut tx: TransactionRequest| {
        tx.nonce = Some(7);
        tx.gas = Some(60_000);
        tx.max_fee_per_gas = Some(100);
        tx.max_priority_fee_per_gas = Some(2);
        tx
    };
    let sign = |tx: TransactionRequest| {
        let wallet = wallet.clone();
        async move { tx.build(&wallet).await.unwrap().encoded_2718() }
    };
    let good = fill(intent.request(chain));
    let raw = sign(good.clone()).await;
    assert!(verify_envelope(&raw, &good, chain, intent).is_ok());

    // 거래는 그대로인데 기대가 다른 경우.
    let usdc = Intent::parse(chain, signer.address(), "USDC", PAYEE, "1").unwrap();
    let eth = Intent::parse(chain, signer.address(), "ETH", TOKEN, "1").unwrap();
    for wrong in [
        of(OTHER, 18, PAYEE, "1"),
        of(TOKEN, 18, OTHER, "1"),
        of(TOKEN, 18, PAYEE, "2"),
        usdc,
        eth,
    ] {
        assert!(verify_envelope(&raw, &good, chain, wrong).is_err());
    }
    assert!(verify_envelope(&raw, &good, BASE_MAINNET, intent).is_err());

    // 요청과 서명이 함께 변조된 경우.
    let suffix = kura_shared::erc8021::kura_data_suffix();
    let input = good.input.input().unwrap().to_vec();
    let bare = &input[..68];
    let mut approve = input.clone();
    approve[..4].copy_from_slice(&[0x09, 0x5e, 0xa7, 0xb3]);
    let mut dirty = input.clone();
    dirty[4] = 1;
    let listed = TransactionRequest {
        access_list: Some(AccessList(vec![AccessListItem {
            address: intent.to,
            storage_keys: vec![],
        }])),
        ..good.clone()
    };
    for bad in [
        good.clone().with_to(OTHER.parse().unwrap()),
        good.clone().with_to(chain.usdc_address),
        good.clone().with_value(U256::ONE),
        good.clone().with_chain_id(BASE_MAINNET.chain_id),
        good.clone().with_input(bare.to_vec()),
        good.clone().with_input([bare, suffix, suffix].concat()),
        good.clone().with_input([bare, &[0], suffix].concat()),
        good.clone().with_input(approve),
        good.clone().with_input(dirty),
        good.clone().with_input(suffix.to_vec()),
        fill(of(TOKEN, 18, PAYEE, "2").request(chain)),
        fill(of(TOKEN, 18, OTHER, "1").request(chain)),
        listed,
    ] {
        let raw = sign(bad.clone()).await;
        assert!(verify_envelope(&raw, &bad, chain, intent).is_err());
        assert!(verify_envelope(&raw, &good, chain, intent).is_err());
    }
}

#[tokio::test]
async fn registered_token_is_previewed_sent_and_recorded_without_spending_limits() {
    let _serial = TEST_GATE.lock().await;
    let dir = scope("erc20-send");
    for (i, decimals) in [0u8, 6, 18, 36].into_iter().enumerate() {
        let t = token(TOKEN, "DAI", decimals);
        let _ = tokens::remove(active_chain(), TOKEN);
        register(&t);
        let units = U256::from(1_000_000) * U256::from(10).pow(U256::from(decimals));
        let _rpc = token_rpc(decimals, move |r| {
            is_call(r, crate::chain::IERC20::balanceOfCall::SELECTOR)
                .then(|| Reply::Ok(word(units)))
        });
        let amount = (i + 2).to_string();
        let p = preview(&t, PAYEE, &amount).await.unwrap();
        assert_eq!(p.status, SimulationStatus::Ok, "{:?}", p.error_code);
        let sender = &p.changes[0];
        assert_eq!((sender.token.as_str(), sender.decimals), ("DAI", decimals));
        assert_eq!(sender.before, units.to_string());
        let delta = parse_units_exact(&amount, decimals).unwrap();
        assert_eq!(sender.delta, format!("-{delta}"));
        assert_eq!(p.changes[2].token, "ETH");

        let hash = send(&t, &amount, &p).await.unwrap();
        let row = get_history(None).unwrap().remove(0);
        assert_eq!(
            (row.status.as_str(), row.detail.as_str()),
            ("sent", hash.as_str())
        );
        assert_eq!(
            (row.token.as_str(), row.token_address.as_str()),
            ("DAI", TOKEN)
        );
        assert_eq!(row.amount, amount);
        assert_eq!((row.reserved_day, row.spend_owner), (0, None));
        // 한 번 쓴 미리보기로 다시 보낼 수 없다.
        assert_eq!(
            send(&t, &amount, &p).await.unwrap_err().msg,
            "REVIEW_CHANGED"
        );
    }
    no_ledger(&dir.0);
}

#[tokio::test]
async fn submitted_bytes_call_only_the_registered_contract() {
    use alloy::consensus::{Transaction, TxEnvelope};
    use alloy::eips::eip2718::Decodable2718;
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-bytes");
    let t = token(TOKEN, "DAI", 18);
    register(&t);
    let raws = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = raws.clone();
    let _rpc = token_rpc(18, move |r| {
        if r["method"] == "eth_sendRawTransaction" {
            seen.lock()
                .unwrap()
                .push(r["params"][0].as_str().unwrap().into());
        }
        None
    });
    let amount = "0.0000000000005";
    let p = preview(&t, PAYEE, amount).await.unwrap();
    send(&t, amount, &p).await.unwrap();
    let raws = raws.lock().unwrap();
    assert_eq!(raws.len(), 1);
    let bytes = alloy::hex::decode(&raws[0]).unwrap();
    let tx = TxEnvelope::decode_2718(&mut bytes.as_slice()).unwrap();
    assert_eq!(tx.to(), Some(TOKEN.parse().unwrap()));
    assert_eq!(tx.chain_id(), Some(active_chain().chain_id));
    assert!(tx.value().is_zero());
    assert_eq!(
        crate::transfer::prepare::decode_transfer(tx.input()).unwrap(),
        (PAYEE.parse().unwrap(), U256::from(500_000))
    );
}

#[tokio::test]
async fn preview_checks_chain_state_before_offering_a_review() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-state");
    let t = token(TOKEN, "DAI", 6);
    {
        let _rpc = token_rpc(6, |r| panic!("unregistered token reached the network: {r}"));
        assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("TOKEN_UNREGISTERED"));
    }
    register(&t);
    let decimals = |reply: fn() -> Reply| {
        token_rpc(6, move |r| {
            never_submits(r);
            is_call(r, tokens::IERC20Meta::decimalsCall::SELECTOR).then(reply)
        })
    };
    for reply in [
        (|| Reply::Ok(word(U256::from(18)))) as fn() -> Reply,
        || Reply::Ok(word(U256::from(262))),
        || Reply::Ok(word(U256::MAX)),
        || Reply::Ok(json!("0x")),
        || Reply::Ok(json!("0x06")),
        || Reply::Revert("0x".into()),
    ] {
        let _rpc = decimals(reply);
        assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("TOKEN_DECIMALS"));
    }

    let transfer = crate::chain::IERC20::transferCall::SELECTOR;
    let returns = |value: Value| {
        token_rpc(6, move |r| {
            never_submits(r);
            (is_call(r, transfer) && !is_subcall(r)).then(|| Reply::Ok(value.clone()))
        })
    };
    let long = format!("0x{:0>64}{:0>64}", 1, 1);
    for bad in [
        word(U256::from(0)),
        word(U256::from(2)),
        word(U256::MAX),
        json!("0x01"),
        json!("0x00"),
        json!(long),
    ] {
        let _rpc = returns(bad.clone());
        assert_eq!(
            blocked(&t, PAYEE, "0.1").await,
            Some("TOKEN_TRANSFER"),
            "{bad}"
        );
    }
    for good in [word(U256::from(1)), json!("0x")] {
        let _rpc = returns(good);
        assert!(preview(&t, PAYEE, "0.1").await.unwrap().review_id.is_some());
    }

    let _rpc = token_rpc(6, |r| {
        never_submits(r);
        (r["method"] == "eth_getCode" && r["params"][0].as_str()?.to_lowercase() == TOKEN)
            .then(|| Reply::Ok(json!("0x")))
    });
    assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("TOKEN_CODE"));

    let _rpc = token_rpc(6, never_submits);
    // 가짜 체인의 토큰 잔액은 1_000_000 최소 단위다.
    assert!(preview(&t, PAYEE, "1").await.unwrap().review_id.is_some());
    assert_eq!(blocked(&t, PAYEE, "1.000001").await, Some("TOKEN_BALANCE"));
    assert_eq!(blocked(&t, TOKEN, "0.1").await, Some("TOKEN_RECIPIENT"));
    assert_eq!(
        blocked(&t, PAYEE, "0.0000001").await,
        Some("INVALID_PAYMENT")
    );

    let balance_of = crate::chain::IERC20::balanceOfCall::SELECTOR;
    let _rpc = token_rpc(6, move |r| {
        never_submits(r);
        is_call(r, balance_of).then(|| Reply::Ok(word(U256::MAX)))
    });
    assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("OVERFLOW"));
    let _rpc = token_rpc(6, move |r| {
        never_submits(r);
        is_call(r, balance_of).then(|| Reply::Ok(json!("0x01")))
    });
    assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("TOKEN_STATE"));
    let _rpc = token_rpc(6, |r| {
        never_submits(r);
        (r["method"] == "eth_getBalance").then(|| Reply::Ok(json!("0x0")))
    });
    assert_eq!(blocked(&t, PAYEE, "0.1").await, Some("ETH_BALANCE"));
}

/// 기호가 같은 다른 계약, 바뀐 자릿수, 다른 체인·계정의 미리보기로는 서명하지 않는다.
#[tokio::test]
async fn review_is_bound_to_contract_scale_chain_and_account() {
    let _serial = TEST_GATE.lock().await;
    let dir = scope("erc20-bind");
    let (t, twin) = (token(TOKEN, "DAI", 6), token(OTHER, "DAI", 6));
    register(&t);
    register(&twin);
    let _rpc = token_rpc(6, never_submits);
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    let chain = active_chain().chain_id;
    let changed =
        |r: Result<String, ManualSendError>| assert_eq!(r.unwrap_err().msg, "REVIEW_CHANGED");

    changed(send(&twin, "0.5", &p).await);
    changed(send(&t, "0.6", &p).await);
    let usdc = crate::transfer::send_usdc(
        "pw".into(),
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        p.review_id.clone(),
        Some(true),
        p.fee_ceiling_wei.clone(),
    );
    changed(usdc.await);
    for (chain_id, account) in [(BASE_MAINNET.chain_id, 0), (chain, 1)] {
        let r = send_erc20(
            "pw".into(),
            TOKEN.into(),
            PAYEE.into(),
            "0.5".into(),
            chain_id,
            account,
            p.review_id.clone(),
            Some(true),
            p.fee_ceiling_wei.clone(),
        );
        assert!(r.await.is_err());
    }
    // 기호를 속인 미리보기 요청과 USDC 미리보기도 섞이지 않는다.
    let lied = preview_send(
        "USDT".into(),
        Some(TOKEN.into()),
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        None,
    );
    assert_eq!(lied.await.unwrap_err(), "REVIEW_CHANGED");
    let usdc = preview_send(
        "USDC".into(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        None,
    )
    .await
    .unwrap();
    changed(send(&t, "0.5", &usdc).await);
    let named = preview_send(
        t.review_key(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        None,
    );
    assert_eq!(named.await.unwrap().error_code, Some("INVALID_PAYMENT"));

    // 지운 뒤 자릿수를 바꿔 다시 등록하면 이전 검토는 쓸 수 없다.
    tokens::remove(active_chain(), TOKEN).unwrap();
    let gone = send(&t, "0.5", &p).await.unwrap_err().msg;
    assert!(gone.contains("TOKEN_UNREGISTERED"), "{gone}");
    register(&token(TOKEN, "DAI", 7));
    changed(send(&t, "0.5", &p).await);
    assert!(get_history(None).unwrap().is_empty());
    no_ledger(&dir.0);
}

/// 등록 목록은 체인마다 따로라서 다른 네트워크에 등록한 계약은 찾지 못한다.
#[tokio::test]
async fn registration_is_looked_up_on_the_pinned_chain() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-chain");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    let here = active_chain();
    assert_eq!(
        registered(here, &TOKEN.to_uppercase().replace("0X", "0x")),
        Ok(t)
    );
    assert_eq!(here.chain_id, BASE_SEPOLIA.chain_id);
    with_pinned_chain(BASE_MAINNET.chain_id, async {
        assert!(registered(active_chain(), TOKEN).is_err());
    })
    .await;
    std::fs::write(
        crate::store::data_dir().unwrap().join(chain_file("tokens")),
        "{broken",
    )
    .unwrap();
    assert!(registered(here, TOKEN).is_err());
}

#[tokio::test]
async fn final_check_stops_on_higher_fees_removed_tokens_and_wrong_password() {
    let _serial = TEST_GATE.lock().await;
    let dir = scope("erc20-final");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    let mode = Arc::new(AtomicU64::new(0));
    let seen = mode.clone();
    let chain = active_chain();
    let _rpc = token_rpc(6, move |r| {
        never_submits(r);
        match (seen.load(Ordering::Relaxed), r["method"].as_str()?) {
            (1, "eth_maxPriorityFeePerGas") => Some(Reply::Ok("0x3".into())),
            (2, "eth_estimateGas") => {
                let scope = tokens::remove(chain, TOKEN);
                assert!(scope.is_ok());
                None
            }
            _ => None,
        }
    });
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    let bad = send_erc20(
        "wrong".into(),
        TOKEN.into(),
        PAYEE.into(),
        "0.5".into(),
        chain.chain_id,
        0,
        p.review_id.clone(),
        Some(true),
        p.fee_ceiling_wei.clone(),
    );
    assert!(bad.await.is_err());
    let row = get_history(None).unwrap().remove(0);
    assert_eq!(
        (row.status.as_str(), row.token_address.as_str()),
        ("failed", TOKEN)
    );

    mode.store(1, Ordering::Relaxed);
    assert_eq!(send(&t, "0.5", &p).await.unwrap_err().msg, "REVIEW_CHANGED");
    mode.store(2, Ordering::Relaxed);
    let removed = send(&t, "0.5", &p).await.unwrap_err().msg;
    assert!(removed.contains("TOKEN_UNREGISTERED"), "{removed}");
    assert_eq!(get_history(None).unwrap().len(), 1);
    no_ledger(&dir.0);
}

/// 긴급 잠금 중이거나 다른 송금이 진행 중이면 미리보기가 있어도 보내지 않는다.
#[tokio::test]
async fn gate_and_operation_guards_apply() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-gate");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    let _rpc = token_rpc(6, never_submits);
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    {
        let _busy = FINANCE_GATE.try_enter(FinanceOp::ManualSend).unwrap();
        assert!(send(&t, "0.5", &p).await.is_err());
    }
    let keys = crate::wallet::unlock_verified("pw").unwrap();
    let policy = VerifiedPolicy::for_payment(&keys).unwrap();
    for op in [FinanceOp::AutoApproval, FinanceOp::ManualApproval] {
        let permit = FINANCE_GATE.try_enter(op).unwrap();
        let r = do_send_erc20(&permit, &policy, &keys.payment, &t, PAYEE, "0.5", U256::MAX).await;
        assert!(matches!(r, Err(SendError::Failed(m)) if m.contains("INVALID_PAYMENT")));
    }
    assert!(get_history(None).unwrap().is_empty());
}

fn rows_with(status: &str) -> HistoryEntry {
    let row = get_history(None).unwrap().remove(0);
    assert_eq!(row.status, status);
    assert_eq!(row.token_address, TOKEN);
    row
}

#[tokio::test]
async fn rejected_and_unknown_submissions_are_recorded_without_refunds() {
    let _serial = TEST_GATE.lock().await;
    let dir = scope("erc20-outcome");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    {
        let _rpc = token_rpc(6, |r| {
            (r["method"] == "eth_sendRawTransaction").then_some(Reply::Error(
                "execution reverted: ERC20: transfer amount exceeds balance",
            ))
        });
        let p = preview(&t, PAYEE, "0.5").await.unwrap();
        let err = send(&t, "0.5", &p).await.unwrap_err();
        assert!(
            err.msg.contains("DAI") && !err.msg.contains("USDC"),
            "{}",
            err.msg
        );
        assert_eq!(rows_with("failed").detail, "TRANSFER_FAILED");
    }
    let wrong = alloy::primitives::B256::repeat_byte(1);
    let _rpc = token_rpc(6, move |r| {
        (r["method"] == "eth_sendRawTransaction").then(|| Reply::Ok(json!(wrong)))
    });
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    let err = send(&t, "0.5", &p).await.unwrap_err();
    assert!(err.msg.contains("HASH_MISMATCH"));
    let mut row = rows_with("unknown");
    // 결과를 모르는 송금은 같은 미리보기로 다시 보낼 수 없다.
    assert_eq!(send(&t, "0.5", &p).await.unwrap_err().msg, "REVIEW_CHANGED");

    // 체인에서 실패로 확정돼도 환불할 예약이 없어 장부를 만들지 않는다.
    let (moved, _) = crate::confirm::apply_verdict(&mut row, &crate::confirm::Verdict::Reverted);
    assert!(moved && row.checked && row.status == "reverted");
    let path = dir.0.join(chain_file("history"));
    crate::store::write_json(path, &[row]).unwrap();
    assert_eq!(crate::confirm::tick_for_test().await.unwrap(), 0);
    rows_with("reverted");
    no_ledger(&dir.0);
}

#[tokio::test]
async fn nothing_is_submitted_when_the_record_cannot_be_written() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-record");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    let _rpc = token_rpc(6, never_submits);
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    use crate::store::fault::{next, Fail};
    for (n, fault) in [Fail::NotWritten, Fail::NotDurable].into_iter().enumerate() {
        next(fault);
        assert!(send(&t, "0.5", &p).await.is_err());
        assert_eq!(rows_with("failed").detail, "TRANSFER_FAILED");
        assert_eq!(get_history(None).unwrap().len(), n + 1);
    }
}

/// 등록 토큰 송금은 받는 주소 이력에는 들어가고, USDC·ETH 사용액과 반복 판정에는 섞이지 않는다.
#[tokio::test]
async fn token_rows_feed_address_checks_but_not_spending() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-corpus");
    let t = token(TOKEN, "DAI", 18);
    register(&t);
    let _rpc = token_rpc(18, |_| None);
    let amount = "0.000000000000000001";
    let p = preview(&t, PAYEE, amount).await.unwrap();
    send(&t, amount, &p).await.unwrap();

    let chain = active_chain().chain_id;
    let near = format!("{}0000{}", &PAYEE[..20], &PAYEE[24..]);
    let check = crate::similar::check_similar_address(near, chain, 0).unwrap();
    assert!(!check.unreadable && !check.matches.is_empty());

    let spent = serde_json::to_value(crate::limits::get_today_spend().unwrap()).unwrap();
    assert!(parse_usdc_nonneg(spent["usdc"].as_str().unwrap(), 6)
        .unwrap()
        .is_zero());
    let usdc = preview_send(
        "USDC".into(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        None,
    )
    .await
    .unwrap();
    crate::transfer::send_usdc(
        "pw".into(),
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        usdc.review_id,
        Some(true),
        usdc.fee_ceiling_wei,
    )
    .await
    .unwrap();
    let spent = serde_json::to_value(crate::limits::get_today_spend().unwrap()).unwrap();
    assert_eq!(
        parse_usdc_nonneg(spent["usdc"].as_str().unwrap(), 6).unwrap(),
        U256::from(500_000)
    );
    let rows = get_history(None).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].token_address.is_empty() && rows[0].spend_owner.is_some());
}

/// 저장된 토큰 기호가 온체인 symbol() 과 다르면 미리보기와 송금 모두 fail-closed 로 차단한다.
#[tokio::test]
async fn spoofed_token_symbol_blocks_preview_and_send() {
    let _serial = TEST_GATE.lock().await;
    let _dir = scope("erc20-symbol-spoof");
    let t = token(TOKEN, "DAI", 6);
    register(&t);
    let spoof = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let spoof_rpc = spoof.clone();
    let _rpc = token_rpc(6, move |req| {
        if spoof_rpc.load(Ordering::SeqCst)
            && is_call(req, crate::tokens::IERC20Meta::symbolCall::SELECTOR)
        {
            let encoded =
                crate::tokens::IERC20Meta::symbolCall::abi_encode_returns(&"WETH".to_string());
            return Some(Reply::Ok(json!(alloy::hex::encode_prefixed(encoded))));
        }
        never_submits(req)
    });
    // 정상 기호로 미리보기를 받은 뒤 온체인 기호가 달라지면 송금 직전에 차단한다.
    let p = preview(&t, PAYEE, "0.5").await.unwrap();
    assert_eq!(p.status, SimulationStatus::Ok);
    spoof.store(true, Ordering::SeqCst);
    assert_eq!(blocked(&t, PAYEE, "0.5").await, Some("TOKEN_SYMBOL"));
    let err = send(&t, "0.5", &p).await.unwrap_err();
    assert!(err.msg.contains("DAI") || err.msg.contains("기호") || err.msg.contains("symbol"), "{}", err.msg);
}
