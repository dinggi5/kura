// 목 RPC 로 조회·미리보기·서명·제출·내역 마감까지 금고 파이프라인 전체를 검증한다.
use super::abi::{IKuraVault, IKuraVaultFactory, Policy};
use super::intent::NormalizedVaultIntent;
use super::prepare::checked_vault_tx;
use super::tests::policy_input;
use super::*;
use crate::chain::{active_chain, BASE_MAINNET, BASE_SEPOLIA};
use crate::finance::{GateError, FINANCE_GATE, TEST_GATE};
use crate::simulate::multicall::MULTICALL3_ADDRESS;
use crate::simulate::tests::{data, is_subcall, payment_rpc, Reply, Server, MULTICALL3_CODE};
use crate::store::test_dir;
use alloy::consensus::{TxEip1559, TxEnvelope};
use alloy::network::eip2718::Decodable2718;
use alloy::primitives::{hex, Address, TxKind, U256};
use alloy::sol_types::{SolCall, SolError, SolValue};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const VAULT: Address = Address::repeat_byte(0x5a);
const PREDICTED: Address = Address::repeat_byte(0x5b);
const OTHER: Address = Address::repeat_byte(0x4c);
const TOKEN: Address = Address::repeat_byte(0x8d);
const SALT: &str = "0x00000000000000000000000000000000000000000000000000000000000000aa";

#[derive(Clone, Copy, PartialEq)]
enum Send {
    Ok,
    Drop,
    Reject,
    WrongHash,
}

struct EmergencyLockGuard;
impl EmergencyLockGuard {
    fn lock() -> Self {
        FINANCE_GATE.set_emergency_locked(true);
        Self
    }
}
impl Drop for EmergencyLockGuard {
    fn drop(&mut self) {
        FINANCE_GATE.set_emergency_locked(false);
    }
}

struct SealBlockGuard;
impl SealBlockGuard {
    fn block() -> Self {
        FINANCE_GATE.set_seal_blocked(true);
        Self
    }
}
impl Drop for SealBlockGuard {
    fn drop(&mut self) {
        FINANCE_GATE.set_seal_blocked(false);
    }
}

struct Chain {
    owner: Address,
    spender: Address,
    destination: Address,
    paused: bool,
    is_vault: bool,
    token: Address,
    valid_until: u64,
    per_tx: u128,
    remaining: U256,
    predicted_deployed: bool,
    revert: Option<Vec<u8>>,
    send: Send,
    lookup_found: bool,
    receipt_status: Option<bool>,
    priority: u64,
    rpc_chain: Option<u64>,
    mc3_code: Option<String>,
    delay: Option<std::time::Duration>,
    delay_hit: Option<Arc<tokio::sync::Notify>>,
    /// 목 Multicall3 하위 요청을 뺀 실제 RPC 호출 수와 내역.
    calls: usize,
    top: Vec<Value>,
    sent: Vec<Vec<u8>>,
}

type Shared = Arc<Mutex<Chain>>;

fn factory() -> Address {
    BASE_SEPOLIA.vault_factory.unwrap()
}

fn writes() -> [[u8; 4]; 5] {
    [
        IKuraVault::pullCall::SELECTOR,
        IKuraVault::setPolicyCall::SELECTOR,
        IKuraVault::pauseCall::SELECTOR,
        IKuraVault::unpauseCall::SELECTOR,
        IKuraVault::emergencyWithdrawCall::SELECTOR,
    ]
}

fn ok(bytes: Vec<u8>) -> Option<Reply> {
    Some(Reply::Ok(json!(hex::encode_prefixed(bytes))))
}

fn vault_call(c: &Chain, sel: [u8; 4], input: &[u8]) -> Option<Reply> {
    use IKuraVault as V;
    if writes().contains(&sel) {
        assert!(
            kura_shared::erc8021::strip_kura_suffix(input).is_some(),
            "vault write simulation must carry ERC-8021 suffix"
        );
        return match &c.revert {
            Some(data) => Some(Reply::Revert(hex::encode_prefixed(data))),
            None => ok(vec![]),
        };
    }
    let policy = Policy {
        spender: c.spender,
        periodDuration: 86_400,
        destination: c.destination,
        validUntil: c.valid_until,
        perTxLimit: c.per_tx,
        periodLimit: 5_000_000,
    };
    let bytes = match sel {
        s if s == V::tokenCall::SELECTOR => c.token.abi_encode(),
        s if s == V::ownerCall::SELECTOR => c.owner.abi_encode(),
        s if s == V::pendingOwnerCall::SELECTOR => Address::ZERO.abi_encode(),
        s if s == V::pausedCall::SELECTOR => c.paused.abi_encode(),
        s if s == V::policyCall::SELECTOR => policy.abi_encode(),
        s if s == V::periodStateCall::SELECTOR => (U256::from(250_000), U256::from(777)).abi_encode_params(),
        s if s == V::currentPeriodSpentCall::SELECTOR => U256::from(250_000).abi_encode(),
        s if s == V::remainingInPeriodCall::SELECTOR => c.remaining.abi_encode(),
        s if s == V::maxPullableCall::SELECTOR => U256::from(c.per_tx).min(c.remaining).abi_encode(),
        other => panic!("unexpected vault selector {}", hex::encode(other)),
    };
    ok(bytes)
}

fn handle(s: &Shared, req: &Value) -> Option<Reply> {
    let mut c = s.lock().unwrap();
    if !is_subcall(req) {
        c.calls += 1;
        c.top.push(req.clone());
    }
    let p = &req["params"];
    match req["method"].as_str()? {
        "eth_chainId" => c.rpc_chain.map(|id| Reply::Ok(json!(format!("{id:#x}")))),
        "eth_maxPriorityFeePerGas" => Some(Reply::Ok(json!(format!("{:#x}", c.priority)))),
        "eth_getCode" => {
            let a: Address = p[0].as_str()?.parse().ok()?;
            if a == MULTICALL3_ADDRESS {
                return c.mc3_code.clone().map(|code| Reply::Ok(json!(code)));
            }
            let code = a == factory() || a == VAULT || a == TOKEN || (a == PREDICTED && c.predicted_deployed);
            code.then(|| match c.delay {
                Some(wait) if a == VAULT => {
                    if let Some(hit) = &c.delay_hit {
                        hit.notify_one();
                    }
                    Reply::Delay(wait, json!("0x6000"))
                }
                _ => Reply::Ok(json!("0x6000")),
            })
        }
        "eth_sendRawTransaction" => {
            let raw = hex::decode(p[0].as_str()?).ok()?;
            c.sent.push(raw);
            match c.send {
                Send::Ok => None,
                Send::Drop => Some(Reply::Drop),
                Send::Reject => Some(Reply::Error("insufficient funds for gas * price + value")),
                Send::WrongHash => Some(Reply::Ok(json!(format!("0x{}", "fe".repeat(32))))),
            }
        }
        "eth_getTransactionByHash" => {
            if !c.lookup_found {
                return None;
            }
            let h = p[0].as_str()?;
            Some(Reply::Ok(json!({
                "blockHash": null, "blockNumber": null,
                "from": "0x1111111111111111111111111111111111111111",
                "gas": "0x5208", "gasPrice": "0x16", "maxFeePerGas": "0x16",
                "maxPriorityFeePerGas": "0x2", "hash": h, "input": "0x", "nonce": "0x7",
                "to": "0x2222222222222222222222222222222222222222",
                "transactionIndex": null, "value": "0x0", "type": "0x2",
                "accessList": [], "chainId": "0x14a34",
                "v": "0x0", "yParity": "0x0", "r": "0x1", "s": "0x1"
            })))
        }
        "eth_getTransactionReceipt" => {
            let h = p[0].as_str()?;
            match c.receipt_status {
                None => Some(Reply::Ok(Value::Null)),
                Some(ok_flag) => Some(Reply::Ok(json!({
                    "transactionHash": h,
                    "status": if ok_flag { "0x1" } else { "0x0" }
                }))),
            }
        }
        "eth_call" => {
            let to: Address = p[0]["to"].as_str()?.parse().ok()?;
            let input = hex::decode(data(req)).ok()?;
            let sel: [u8; 4] = input.get(..4)?.try_into().ok()?;
            if to == factory() {
                use IKuraVaultFactory as F;
                return match sel {
                    s if s == F::usdcCall::SELECTOR => ok(BASE_SEPOLIA.usdc_address.abi_encode()),
                    s if s == F::isVaultCall::SELECTOR => {
                        let req_addr = Address::from_slice(&input[16..36]);
                        let registered = match req_addr {
                            a if a == PREDICTED => c.predicted_deployed,
                            a if a == VAULT => c.is_vault,
                            _ => false,
                        };
                        ok(registered.abi_encode())
                    }
                    s if s == F::predictVaultAddressCall::SELECTOR => ok(PREDICTED.abi_encode()),
                    s if s == F::createVaultCall::SELECTOR => {
                        assert!(
                            kura_shared::erc8021::strip_kura_suffix(&input).is_some(),
                            "createVault simulation must carry ERC-8021 suffix"
                        );
                        ok(PREDICTED.abi_encode())
                    }
                    other => panic!("unexpected factory selector {}", hex::encode(other)),
                };
            }
            if to == TOKEN {
                return Some(Reply::Revert("0x".into()));
            }
            ((to == VAULT) || (to == PREDICTED && c.predicted_deployed))
                .then(|| vault_call(&c, sel, &input))
                .flatten()
        }
        _ => None,
    }
}

struct Env {
    state: Shared,
    me: Address,
    chain_id: u64,
    _rpc: Server,
    dir: test_dir::Guard,
}

fn env(tag: &str) -> Env {
    let dir = test_dir::use_temp(tag);
    crate::wallet::fixture_wallet();
    let me: Address = crate::wallet::active_account().unwrap().address.parse().unwrap();
    let state = Arc::new(Mutex::new(Chain {
        owner: me,
        spender: me,
        destination: me,
        paused: false,
        is_vault: true,
        token: BASE_SEPOLIA.usdc_address,
        valid_until: u64::MAX,
        per_tx: 1_000_000,
        remaining: U256::from(4_750_000),
        predicted_deployed: false,
        revert: None,
        send: Send::Ok,
        lookup_found: false,
        receipt_status: None,
        priority: 2,
        rpc_chain: None,
        mc3_code: None,
        delay: None,
        delay_hit: None,
        calls: 0,
        top: vec![],
        sent: vec![],
    }));
    let shared = state.clone();
    let rpc = payment_rpc(move |req| handle(&shared, req));
    assert_eq!(active_chain().chain_id, BASE_SEPOLIA.chain_id);
    Env {
        state,
        me,
        chain_id: BASE_SEPOLIA.chain_id,
        _rpc: rpc,
        dir,
    }
}

impl Env {
    fn set(&self, edit: impl FnOnce(&mut Chain)) {
        edit(&mut self.state.lock().unwrap());
    }

    async fn preview(&self, action: &VaultAction) -> VaultPreview {
        preview_vault_action(action.clone(), self.chain_id, 0).await.unwrap()
    }

    async fn run(
        &self,
        action: &VaultAction,
        confirmed: Option<bool>,
    ) -> Result<VaultExecResult, crate::transfer::ManualSendError> {
        let p = self.preview(action).await;
        assert_eq!(p.status, SimulationStatus::Ok, "{:?} {:?}", p.error_code, p.detail);
        execute_vault_action(
            "pw".into(),
            action.clone(),
            self.chain_id,
            0,
            p.review_id,
            p.fee_ceiling_wei,
            confirmed,
            None,
        )
        .await
    }

    /// 마지막 제출 tx 를 풀어 EIP-1559 와 Kura 접미사를 확인하고 순수 ABI 를 돌려준다.
    fn last_tx(&self) -> (TxEip1559, Vec<u8>) {
        let raw = self.state.lock().unwrap().sent.last().unwrap().clone();
        let envelope = TxEnvelope::decode_2718(&mut raw.as_slice()).unwrap();
        let tx = envelope.as_eip1559().unwrap().tx().clone();
        assert_eq!(tx.chain_id, self.chain_id);
        assert!(tx.value.is_zero() && tx.access_list.is_empty());
        let payload = kura_shared::erc8021::strip_kura_suffix(&tx.input).unwrap().to_vec();
        (tx, payload)
    }

    fn sent(&self) -> usize {
        self.state.lock().unwrap().sent.len()
    }

    fn owner(&self) -> crate::policy::WalletOwner {
        crate::wallet::identity::current_root_owner().unwrap()
    }
}

fn latest() -> crate::history::HistoryEntry {
    crate::history::get_history(None).unwrap().remove(0)
}

fn vault_str() -> String {
    VAULT.to_string()
}

#[tokio::test]
async fn status_reads_nothing_until_connected_and_reports_every_role() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-status");
    let status = get_vault_status(Some(e.chain_id)).await.unwrap();
    assert!(!status.connected && status.vault.is_none() && status.factory_available);
    assert_eq!(status.factory_address, Some(factory().to_string()));
    assert_eq!(e.state.lock().unwrap().calls, 0);
    assert_eq!(get_vault_status(Some(BASE_MAINNET.chain_id)).await.unwrap_err(), CHANGED);

    let status = connect_vault(vault_str(), e.chain_id).await.unwrap();
    let v = status.vault.unwrap();
    assert!(status.connected);
    assert_eq!((v.address.clone(), v.factory.clone()), (vault_str(), factory().to_string()));
    assert_eq!(v.token, BASE_SEPOLIA.usdc_address.to_string());
    assert_eq!((v.balance_usdc.as_str(), v.balance_units.as_str()), ("1", "1000000"));
    assert_eq!(v.policy.per_tx_limit_usdc, "1");
    assert_eq!(v.policy.period_limit_units, "5000000");
    assert!(v.policy.is_unlimited_expiry && v.policy.valid_until.is_none());
    assert_eq!((v.period_spent_usdc.as_str(), v.period_end), ("0.25", 777));
    assert_eq!(v.remaining_in_period_usdc, "4.75");
    assert_eq!(v.max_pullable_usdc, "1");
    assert_eq!((v.role, v.owner_account_index, v.is_external_owner), (VaultRole::OwnerAndSpender, Some(0), false));
    assert!(v.pending_owner.is_none() && !v.paused);
    let record = storage::load_record(&e.owner(), e.chain_id).unwrap().unwrap();
    assert_eq!(record.vault().unwrap(), VAULT);

    for (owner, spender, role) in [
        (OTHER, e.me, VaultRole::SpenderOnly),
        (e.me, OTHER, VaultRole::OwnerOnly),
        (OTHER, OTHER, VaultRole::WatchOnly),
    ] {
        e.set(|c| (c.owner, c.spender) = (owner, spender));
        let v = get_vault_status(None).await.unwrap().vault.unwrap();
        assert_eq!(v.role, role);
        assert_eq!(v.is_external_owner, owner == OTHER);
        assert_eq!(v.owner_account_index, (owner == e.me).then_some(0));
        assert_eq!(v.connected_at, record.connected_at);
    }
    let status = disconnect_vault(e.chain_id).await.unwrap();
    assert!(!status.connected);
    assert!(storage::load_record(&e.owner(), e.chain_id).unwrap().is_none());
}

#[tokio::test]
async fn status_rejects_foreign_vaults_tokens_rpc_chains_and_undeployed_factories() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-foreign");
    e.set(|c| c.is_vault = false);
    let err = connect_vault(vault_str(), e.chain_id).await.unwrap_err();
    assert!(err.contains("NOT_KURA_VAULT") && !err.contains("rpc-"), "{err}");
    e.set(|c| (c.is_vault, c.token) = (true, TOKEN));
    let err = connect_vault(vault_str(), e.chain_id).await.unwrap_err();
    assert!(err.contains("VAULT_TOKEN_MISMATCH"), "{err}");
    e.set(|c| (c.token, c.rpc_chain) = (BASE_SEPOLIA.usdc_address, Some(BASE_MAINNET.chain_id)));
    let err = connect_vault(vault_str(), e.chain_id).await.unwrap_err();
    assert!(err.contains("CHAIN_ID"), "{err}");
    assert!(storage::load_record(&e.owner(), e.chain_id).unwrap().is_none());
    let p = e.preview(&VaultAction::Pause { vault: vault_str() }).await;
    assert_eq!((p.status, p.error_code), (SimulationStatus::Failed, Some("CHAIN_ID")));

    // 메인넷은 팩토리가 없어 RPC 를 부르기 전에 닫힌다.
    let intent = NormalizedVaultIntent::parse(&VaultAction::Pause { vault: vault_str() }, BASE_MAINNET).unwrap();
    let calls = e.state.lock().unwrap().calls;
    let err = checked_vault_tx("https://unused.invalid", BASE_MAINNET, e.me, intent, &[]).await.err().unwrap();
    assert_eq!(err.code, "VAULT_UNAVAILABLE");
    assert_eq!(e.state.lock().unwrap().calls, calls);
    let server = crate::simulate::tests::serve(|req| crate::simulate::tests::normal(req, BASE_MAINNET)).await;
    let err = crate::simulate::rpc::pinned(&server.url, BASE_MAINNET, |at| async move {
        query::verify_factory_and_vault(&at, BASE_MAINNET, VAULT).await
    })
    .await
    .unwrap_err();
    assert_eq!(err.code, "VAULT_UNAVAILABLE");
}

#[tokio::test]
async fn create_vault_predicts_signs_with_suffix_and_saves_only_when_empty() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-create");
    let predicted = predict_vault_address(e.me.to_string(), SALT.into(), e.chain_id, 0).await.unwrap();
    assert_eq!(predicted, PREDICTED.to_string());
    let action = VaultAction::CreateVault {
        owner: e.me.to_string(),
        policy: policy_input(),
        salt: SALT.into(),
    };
    let out = e.run(&action, None).await.unwrap();
    assert!(out.saved && out.tx_hash.starts_with("0x"));
    assert_eq!((out.vault_address.as_str(), out.action_kind), (PREDICTED.to_string().as_str(), "create_vault"));
    let (tx, payload) = e.last_tx();
    assert_eq!(tx.to, TxKind::Call(factory()));
    let call = IKuraVaultFactory::createVaultCall::abi_decode(&payload).unwrap();
    assert_eq!((call.owner, call.userSalt.to_string()), (e.me, SALT.to_string()));
    assert_eq!(call.initialPolicy.perTxLimit, 1_000_000);
    let row = latest();
    assert_eq!((row.vault_action.as_str(), row.status.as_str()), ("vault_create", "sent"));
    assert_eq!((row.token.as_str(), row.vault_address.as_str()), ("VAULT", PREDICTED.to_string().as_str()));
    assert_eq!(row.detail, out.tx_hash);
    let saved_rec = storage::load_record(&e.owner(), e.chain_id).unwrap().unwrap();
    assert_eq!(saved_rec.vault().unwrap(), PREDICTED);
    assert_eq!(saved_rec.deploy_tx.as_deref(), Some(out.tx_hash.as_str()));

    // 채굴 전 조회는 오류 대신 pending_deploy 로 반환하고, 리버트 시 failed = true 로 표시한다.
    let pending = get_vault_status(Some(e.chain_id)).await.unwrap();
    assert!(pending.connected && pending.vault.is_none());
    let pd = pending.pending_deploy.unwrap();
    assert_eq!((pd.address.as_str(), pd.tx_hash.as_str(), pd.failed), (PREDICTED.to_string().as_str(), out.tx_hash.as_str(), false));
    e.set(|c| c.receipt_status = Some(false));
    assert!(get_vault_status(Some(e.chain_id)).await.unwrap().pending_deploy.unwrap().failed);

    // 채굴 완료 후에는 정상 온체인 상태를 반환하고 deploy_tx 를 자동 정리한다.
    e.set(|c| (c.predicted_deployed, c.receipt_status) = (true, Some(true)));
    let ready = get_vault_status(Some(e.chain_id)).await.unwrap();
    assert!(ready.connected && ready.pending_deploy.is_none() && ready.vault.is_some());
    assert!(storage::load_record(&e.owner(), e.chain_id).unwrap().unwrap().deploy_tx.is_none());
    e.set(|c| c.predicted_deployed = false);

    storage::save_record(&e.owner(), e.chain_id, storage::VaultRecord::new(VAULT, factory(), 1)).unwrap();
    let out = e.run(&action, None).await.unwrap();
    assert!(!out.saved);
    assert_eq!(storage::load_record(&e.owner(), e.chain_id).unwrap().unwrap().vault().unwrap(), VAULT);
    // CreateVault 제출 응답이 불명(Unknown)이어도 연결이 비어 있으면 pending_deploy 를 저장해 유실을 막는다.
    storage::remove_record(&e.owner(), e.chain_id).unwrap();
    e.set(|c| (c.send, c.receipt_status) = (Send::Drop, None));
    let err = e.run(&action, None).await.unwrap_err();
    let hash = serde_json::to_value(&err).unwrap()["unknownHash"].as_str().unwrap().to_string();
    let rec = storage::load_record(&e.owner(), e.chain_id).unwrap().unwrap();
    assert_eq!((rec.vault().unwrap(), rec.deploy_tx.as_deref()), (PREDICTED, Some(hash.as_str())));
    e.set(|c| c.send = Send::Ok);
    e.set(|c| c.predicted_deployed = true);
    let p = e.preview(&action).await;
    assert_eq!(p.error_code, Some("ALREADY_DEPLOYED"));
    assert!(p.review_id.is_none());
}

#[tokio::test]
async fn deposit_needs_confirmation_for_external_owners_and_stops_on_owner_change() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-deposit");
    let action = VaultAction::Deposit {
        vault: vault_str(),
        amount_usdc: "0.5".into(),
    };
    let out = e.run(&action, None).await.unwrap();
    let (tx, payload) = e.last_tx();
    assert_eq!(tx.to, TxKind::Call(BASE_SEPOLIA.usdc_address));
    let call = crate::chain::IERC20::transferCall::abi_decode(&payload).unwrap();
    assert_eq!((call.to, call.amount), (VAULT, U256::from(500_000)));
    let row = latest();
    assert_eq!((row.vault_action.as_str(), row.status.as_str(), row.amount.as_str()), ("vault_deposit", "sent", "0.5"));
    assert_eq!((row.detail.clone(), row.spend_owner.clone(), row.reserved_day), (out.tx_hash, None, 0));
    // 금고 입금은 일반 결제 연타 판정에 섞이지 않는다.
    assert_eq!(crate::history::recent_same_payment_secs("USDC".into(), vault_str(), "0.5".into()), None);

    e.set(|c| c.owner = OTHER);
    let p = e.preview(&action).await;
    assert!(p.is_external_owner);
    let exec = |confirmed| {
        execute_vault_action("pw".into(), action.clone(), e.chain_id, 0, p.review_id.clone(), p.fee_ceiling_wei.clone(), confirmed, None)
    };
    assert_eq!(exec(None).await.unwrap_err().msg, "EXTERNAL_OWNER_CONFIRMATION_REQUIRED");
    assert_eq!(exec(Some(false)).await.unwrap_err().msg, "EXTERNAL_OWNER_CONFIRMATION_REQUIRED");
    let sent = e.sent();
    exec(Some(true)).await.unwrap();
    assert_eq!(e.sent(), sent + 1);

    let p = e.preview(&action).await;
    e.set(|c| c.owner = e.me);
    let before = crate::history::get_history(None).unwrap().len();
    let err = execute_vault_action("pw".into(), action.clone(), e.chain_id, 0, p.review_id, p.fee_ceiling_wei, Some(true), None)
        .await
        .unwrap_err();
    assert_eq!(err.msg, CHANGED);
    assert_eq!(e.sent(), sent + 1);
    assert_eq!(crate::history::get_history(None).unwrap().len(), before);
}

#[tokio::test]
async fn pull_signs_for_the_spender_and_blocks_policy_violations_before_signing() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-pull");
    let pull = |amount: &str| VaultAction::Pull {
        vault: vault_str(),
        amount_usdc: amount.into(),
    };
    let out = e.run(&pull("0.25"), None).await.unwrap();
    let (tx, payload) = e.last_tx();
    assert_eq!(tx.to, TxKind::Call(VAULT));
    assert_eq!(IKuraVault::pullCall::abi_decode(&payload).unwrap().amount, U256::from(250_000));
    let row = latest();
    assert_eq!(
        (row.vault_action.as_str(), row.to.clone(), row.vault_address.clone()),
        ("vault_pull", e.me.to_string(), vault_str())
    );
    let list = crate::history::get_history(None).unwrap();
    let deposit = crate::policy::Deposit {
        ts: row.ts,
        token: "USDC".into(),
        from: vault_str(),
        amount: "0.25".into(),
        tx: out.tx_hash.to_ascii_uppercase().replacen("0X", "0x", 1),
        block: 1,
        key: "k".into(),
    };
    assert_eq!(crate::policy::merge_received(list.clone(), &[deposit]).len(), list.len());

    // Pull 미리보기와 실행 사이에 owner 가 destination 을 바꾸면 REVIEW_CHANGED 로 차단한다.
    let p = e.preview(&pull("0.25")).await;
    assert_eq!(p.recipient, e.me.to_string());
    e.set(|c| c.destination = OTHER);
    let sent_before_toctou = e.sent();
    let err = execute_vault_action("pw".into(), pull("0.25"), e.chain_id, 0, p.review_id, p.fee_ceiling_wei, None, None)
        .await
        .unwrap_err();
    assert_eq!(err.msg, CHANGED);
    assert_eq!(e.sent(), sent_before_toctou);
    e.set(|c| c.destination = e.me);

    type Case = (fn(&mut Chain), &'static str, &'static str);
    let cases: [Case; 5] = [
        (|c| c.spender = OTHER, "0.25", "NOT_SPENDER"),
        (|c| c.paused = true, "0.25", "VAULT_PAUSED"),
        (|c| c.valid_until = 1, "0.25", "SESSION_EXPIRED"),
        (|_| {}, "1.5", "EXCEEDS_PER_TX_LIMIT"),
        (|c| c.remaining = U256::from(100_000), "0.25", "EXCEEDS_PERIOD_LIMIT"),
    ];
    let sent = e.sent();
    for (edit, amount, code) in cases {
        e.set(|c| {
            (c.spender, c.paused, c.valid_until, c.remaining) = (e.me, false, u64::MAX, U256::from(4_750_000));
            edit(c);
        });
        let p = e.preview(&pull(amount)).await;
        assert_eq!((p.status, p.error_code), (SimulationStatus::Failed, Some(code)));
        assert!(p.review_id.is_none() && p.detail.is_some());
    }
    assert_eq!(e.sent(), sent);
}

#[tokio::test]
async fn owner_actions_sign_directly_or_hand_off_calldata_to_external_owners() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-owner");
    let withdraw = |asset, amount: &str| VaultAction::EmergencyWithdraw {
        vault: vault_str(),
        asset,
        to: e.me.to_string(),
        amount: amount.into(),
    };
    let set_policy = VaultAction::SetPolicy { vault: vault_str(), policy: policy_input() };
    let cases = [
        (set_policy.clone(), IKuraVault::setPolicyCall::SELECTOR, "vault_policy", false),
        (VaultAction::Pause { vault: vault_str() }, IKuraVault::pauseCall::SELECTOR, "vault_pause", false),
        (VaultAction::Unpause { vault: vault_str() }, IKuraVault::unpauseCall::SELECTOR, "vault_unpause", true),
        (withdraw(WithdrawAsset::Usdc, "0.5"), IKuraVault::emergencyWithdrawCall::SELECTOR, "vault_withdraw", false),
        (withdraw(WithdrawAsset::Eth, "0.5"), IKuraVault::emergencyWithdrawCall::SELECTOR, "vault_withdraw", false),
        (
            withdraw(WithdrawAsset::Erc20 { token_address: TOKEN.to_string() }, "1000"),
            IKuraVault::emergencyWithdrawCall::SELECTOR,
            "vault_withdraw",
            false,
        ),
    ];
    for (action, selector, tag, paused) in cases {
        e.set(|c| c.paused = paused);
        e.run(&action, None).await.unwrap();
        let (tx, payload) = e.last_tx();
        assert_eq!((tx.to, payload[..4].to_vec()), (TxKind::Call(VAULT), selector.to_vec()));
        let row = latest();
        assert_eq!((row.vault_action.as_str(), row.status.as_str()), (tag, "sent"));
    }
    let (_, payload) = e.last_tx();
    let call = IKuraVault::emergencyWithdrawCall::abi_decode(&payload).unwrap();
    assert_eq!((call.asset, call.to, call.amount), (TOKEN, e.me, U256::from(1000)));
    assert_eq!(latest().token, TOKEN.to_string());

    e.set(|c| (c.owner, c.paused) = (OTHER, false));
    let sent = e.sent();
    for action in [set_policy, VaultAction::Pause { vault: vault_str() }, withdraw(WithdrawAsset::Usdc, "0.5")] {
        assert_eq!(e.preview(&action).await.error_code, Some("NOT_OWNER"));
    }
    let err = build_vault_owner_calldata(VaultOwnerAction::Pause, None, e.chain_id).await.unwrap_err();
    assert!(err.contains("VAULT_NOT_CONNECTED"), "{err}");
    connect_vault(vault_str(), e.chain_id).await.unwrap();
    let out = build_vault_owner_calldata(VaultOwnerAction::Pause, None, e.chain_id).await.unwrap();
    assert_eq!((out.onchain_owner, out.to, out.function_signature), (OTHER.to_string(), vault_str(), "pause()"));
    let data = hex::decode(&out.data).unwrap();
    assert_eq!(kura_shared::erc8021::strip_kura_suffix(&data).unwrap(), hex::decode(&out.raw_calldata).unwrap());
    let err = build_vault_owner_calldata(VaultOwnerAction::Unpause, Some(vault_str()), e.chain_id).await.unwrap_err();
    assert!(err.contains("NOT_PAUSED"), "{err}");
    let out = build_vault_owner_calldata(
        VaultOwnerAction::SetPolicy { policy: policy_input() },
        Some(vault_str()),
        e.chain_id,
    )
    .await
    .unwrap();
    assert_eq!(hex::decode(&out.raw_calldata).unwrap()[..4], IKuraVault::setPolicyCall::SELECTOR);
    // 외부 소유자 콜데이터 생성도 잔액 부족·EOA 토큰·eth_call 리버트·팩토리 불일치를 사전 차단한다.
    let err = build_vault_owner_calldata(
        VaultOwnerAction::EmergencyWithdraw {
            asset: WithdrawAsset::Usdc,
            to: e.me.to_string(),
            amount: "999".into(),
        },
        Some(vault_str()),
        e.chain_id,
    )
    .await
    .unwrap_err();
    assert!(err.contains("USDC_BALANCE"), "{err}");
    let err = build_vault_owner_calldata(
        VaultOwnerAction::EmergencyWithdraw {
            asset: WithdrawAsset::Erc20 { token_address: OTHER.to_string() },
            to: e.me.to_string(),
            amount: "1".into(),
        },
        Some(vault_str()),
        e.chain_id,
    )
    .await
    .unwrap_err();
    assert!(err.contains("TOKEN_CODE"), "{err}");
    e.set(|c| c.revert = Some(IKuraVault::EthTransferFailed::SELECTOR.to_vec()));
    let err = build_vault_owner_calldata(
        VaultOwnerAction::EmergencyWithdraw {
            asset: WithdrawAsset::Eth,
            to: e.me.to_string(),
            amount: "0.1".into(),
        },
        Some(vault_str()),
        e.chain_id,
    )
    .await
    .unwrap_err();
    assert!(err.contains("ETH_TRANSFER_FAILED"), "{err}");
    e.set(|c| c.revert = None);
    // 저장 레코드의 팩토리가 공식 팩토리와 다르면 FACTORY_MISMATCH 로 구분한다.
    storage::save_record(&e.owner(), e.chain_id, storage::VaultRecord::new(VAULT, OTHER, 1)).unwrap();
    assert!(get_vault_status(Some(e.chain_id)).await.unwrap_err().contains("FACTORY_MISMATCH"));
    assert!(build_vault_owner_calldata(VaultOwnerAction::Pause, None, e.chain_id)
        .await
        .unwrap_err()
        .contains("FACTORY_MISMATCH"));
    assert_eq!(e.sent(), sent);
}

#[tokio::test]
async fn gates_reverts_fees_and_submission_outcomes_fail_safe() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-gates");
    let deposit = VaultAction::Deposit { vault: vault_str(), amount_usdc: "0.5".into() };

    let p = e.preview(&deposit).await;
    {
        let _lock = EmergencyLockGuard::lock();
        let err = execute_vault_action("pw".into(), deposit.clone(), e.chain_id, 0, p.review_id.clone(), p.fee_ceiling_wei.clone(), None, None)
            .await
            .unwrap_err();
        assert_eq!(err.msg, GateError::EmergencyLocked.user_message());
    }

    let pull = VaultAction::Pull { vault: vault_str(), amount_usdc: "0.25".into() };
    e.set(|c| c.revert = Some(IKuraVault::ExceedsPeriodLimit::SELECTOR.to_vec()));
    let p = e.preview(&pull).await;
    assert_eq!((p.status, p.error_code), (SimulationStatus::Failed, Some("EXCEEDS_PERIOD_LIMIT")));
    assert_eq!(p.detail.as_deref(), abi::error_detail("EXCEEDS_PERIOD_LIMIT"));
    e.set(|c| c.revert = Some(vec![1, 2, 3, 4, 5]));
    assert_eq!(e.preview(&pull).await.error_code, Some("EXECUTION_FAILED"));
    e.set(|c| c.revert = None);

    let p = e.preview(&deposit).await;
    e.set(|c| c.priority = 3);
    let err = execute_vault_action("pw".into(), deposit.clone(), e.chain_id, 0, p.review_id.clone(), p.fee_ceiling_wei.clone(), None, None)
        .await
        .unwrap_err();
    assert_eq!(err.msg, CHANGED);
    let higher = Some("999999999999".to_string());
    let err = execute_vault_action("pw".into(), deposit.clone(), e.chain_id, 0, p.review_id, higher, None, None).await.unwrap_err();
    assert_eq!(err.msg, CHANGED);
    e.set(|c| c.priority = 2);
    assert_eq!(e.sent(), 0);

    e.set(|c| c.send = Send::Drop);
    let err = e.run(&deposit, None).await.unwrap_err();
    let shown = serde_json::to_value(&err).unwrap();
    let hash = shown["unknownHash"].as_str().unwrap().to_string();
    let row = latest();
    assert_eq!((row.status.as_str(), row.detail.as_str(), row.vault_action.as_str()), ("unknown", hash.as_str(), "vault_deposit"));
    assert!(err.msg.contains(&hash) && !err.msg.contains("rpc-"));
    assert_eq!(e.sent(), 2);
    // 멱등 재제출은 정확히 같은 서명 바이트만 재사용한다.
    {
        let s = e.state.lock().unwrap();
        assert_eq!(s.sent[0], s.sent[1]);
    }

    // 응답 유실 뒤 해시 조회로 멤풀 반영이 확인되면 재제출 없이 성공으로 복구한다.
    let before_lookup = e.sent();
    e.set(|c| c.lookup_found = true);
    let recovered = e.run(&deposit, None).await.unwrap();
    assert!(recovered.tx_hash.starts_with("0x"));
    assert_eq!(e.sent(), before_lookup + 1);
    e.set(|c| c.lookup_found = false);

    // 노드가 다른 tx 해시를 돌려주면 재시도 없이 HASH_MISMATCH 불명으로 멈춘다.
    let before_wrong = e.sent();
    e.set(|c| c.send = Send::WrongHash);
    let err = e.run(&deposit, None).await.unwrap_err();
    assert!(err.msg.contains("HASH_MISMATCH"));
    assert_eq!(e.sent(), before_wrong + 1);

    e.set(|c| c.send = Send::Reject);
    let err = e.run(&deposit, None).await.unwrap_err();
    assert!(serde_json::to_value(&err).unwrap()["unknownHash"].is_null());
    assert!(!err.msg.contains("insufficient funds for gas"));
    let row = latest();
    assert_eq!((row.status.as_str(), row.detail.as_str()), ("failed", "VAULT_TX_FAILED"));

    // 선기록 디스크 실패(NotWritten / NotDurable) 시 서명 tx 를 제출하지 않는다.
    e.set(|c| c.send = Send::Ok);
    let before_fault = e.sent();
    for fail in [crate::store::fault::Fail::NotWritten, crate::store::fault::Fail::NotDurable] {
        let p = e.preview(&deposit).await;
        crate::store::fault::next(fail);
        let err = execute_vault_action("pw".into(), deposit.clone(), e.chain_id, 0, p.review_id, p.fee_ceiling_wei, None, None)
            .await
            .unwrap_err();
        assert!(serde_json::to_value(&err).unwrap()["unknownHash"].is_null());
    }
    assert_eq!(e.sent(), before_fault);

    // 금고 기록은 IPC 연타·금액 변경 가드, 유사 주소 말뭉치, 한도 복구·환불에 섞이지 않는다.
    let scope = crate::history::corpus::GuardScope::active().unwrap();
    let burst = crate::history::guard::check_burst_and_amount(
        &scope,
        &crate::history::guard::RequestInfo {
            kind: crate::policy::KIND_TRANSFER,
            token: "USDC",
            to: &vault_str(),
            amount: "0.5",
            target: None,
        },
        crate::store::now_secs(),
    )
    .unwrap();
    assert_eq!((burst.repeat, burst.other_amount.is_none(), burst.count), (None, true, 0));

    let rows = crate::history::get_history(None).unwrap();
    assert!(rows.iter().all(|r| r.spend_owner.is_none() && r.reserved_day == 0 && !r.vault_action.is_empty()));
    assert!(crate::history::reserved::reserved_by(e.chain_id, &e.owner()).unwrap().is_empty());
    assert!(!e.dir.0.join(crate::chain::chain_file("spend")).exists());

    // confirm 은 금고 tx 를 온체인 확정(reverted 포함)하되 spend_owner 가 없으므로 한도 환불을 건드리지 않는다.
    let mut entry = latest();
    entry.status = "sent".into();
    let (changed, _) = crate::confirm::apply_verdict(&mut entry, &crate::confirm::Verdict::Reverted);
    assert!(changed && entry.checked && entry.status == "reverted");
    assert!(!e.dir.0.join(crate::chain::chain_file("spend")).exists());

    let before_seal = e.sent();
    {
        let _seal = SealBlockGuard::block();
        assert_eq!(get_vault_status(None).await.unwrap_err(), crate::seal::gate::BLOCKED);
        assert!(preview_vault_action(deposit.clone(), e.chain_id, 0).await.is_err());
        let err = execute_vault_action("pw".into(), deposit.clone(), e.chain_id, 0, None, Some("1".into()), None, None).await.unwrap_err();
        assert_eq!(err.msg, crate::seal::gate::BLOCKED);
        assert!(build_vault_owner_calldata(VaultOwnerAction::Pause, Some(vault_str()), e.chain_id).await.is_err());
    }
    assert_eq!(e.sent(), before_seal);
}

#[tokio::test]
async fn vault_history_does_not_evict_similar_address_corpus() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-similar");
    let external = "0x1234567890abcdef1234567890abcdef12345678";
    let lookalike = "0x1234567890abcdef1234567890abcdef12345679";
    crate::history::log_attempt("USDC", external, "1", "sent", &format!("0x{}", "11".repeat(32)));
    for i in 0..205u32 {
        crate::history::log_vault_attempt(
            "USDC",
            &e.me.to_string(),
            "0.5",
            "sent",
            &format!("0x{:064x}", i + 1),
            "vault_pull",
            &vault_str(),
        );
    }
    let scope = crate::history::corpus::GuardScope::active().unwrap();
    let check = crate::similar::check_for_scope(lookalike, &scope).unwrap();
    assert!(!check.unreadable);
    assert!(
        check.matches.iter().any(|m| m.address.eq_ignore_ascii_case(external)),
        "금고 기록 205건 뒤에도 기존 외부 송금 주소가 유사 주소 검사에서 유지돼야 한다: {:?}",
        check.matches
    );
}

#[tokio::test]
async fn connected_vault_address_joins_similar_check() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-lookalike");
    let scope = crate::history::corpus::GuardScope::active().unwrap();
    let vault = vault_str().to_ascii_lowercase();
    let mut near = vault.clone();
    let mid = if &near[20..21] == "0" { "1" } else { "0" };
    near.replace_range(20..21, mid);
    super::storage::save_record(
        &scope.root_owner,
        e.chain_id,
        super::storage::VaultRecord::new(vault.parse().unwrap(), Address::repeat_byte(0x11), 1),
    )
    .unwrap();
    let check = crate::similar::check_for_scope(&near, &scope).unwrap();
    assert!(!check.unreadable);
    let hit = check.matches.iter().find(|m| m.address == vault).unwrap();
    assert_eq!(hit.source, crate::similar::AddressSource::Vault);
    // 연결 정보를 읽지 못하면 비슷한 주소가 없다고 단정하지 않는다.
    std::fs::write(super::storage::file_path(), b"{").unwrap();
    assert!(crate::similar::check_for_scope(&near, &scope).unwrap().unreadable);
}

fn is_batch(r: &Value) -> bool {
    r["method"] == "eth_call" && r["params"][0]["to"] == json!(MULTICALL3_ADDRESS)
}

#[tokio::test]
async fn warm_status_is_one_batch_and_concurrent_reads_share_it() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-warm");
    connect_vault(vault_str(), e.chain_id).await.unwrap();
    get_vault_status(None).await.unwrap();
    let calls = || e.state.lock().unwrap().calls;

    let before = calls();
    let v = get_vault_status(None).await.unwrap().vault.unwrap();
    assert_eq!((v.balance_units.as_str(), v.block_number.as_str()), ("1000000", "42"));
    assert_eq!(calls(), before + 1);
    {
        let c = e.state.lock().unwrap();
        let last = c.top.last().unwrap();
        assert!(is_batch(last) && last["params"][1] == "latest", "{last}");
    }

    e.set(|c| c.delay = Some(std::time::Duration::from_millis(100)));
    let before = calls();
    let status = || get_vault_status(None);
    let all = tokio::join!(status(), status(), status(), status(), status());
    for got in [all.0, all.1, all.2, all.3, all.4] {
        assert_eq!(got.unwrap().vault.unwrap().address, vault_str());
    }
    assert_eq!(calls(), before + 1);

    // 합쳐 기다리는 동안 봉인이 막히면 받은 결과를 버리고 모두 BLOCKED 로 돌려준다.
    let hit = Arc::new(tokio::sync::Notify::new());
    e.set(|c| c.delay_hit = Some(hit.clone()));
    let blocker = async {
        hit.notified().await;
        SealBlockGuard::block()
    };
    let (a, b, c, d, f, seal) = tokio::join!(status(), status(), status(), status(), status(), blocker);
    for got in [a, b, c, d, f] {
        assert_eq!(got.unwrap_err(), crate::seal::gate::BLOCKED);
    }
    drop(seal);
    e.set(|c| {
        c.delay = None;
        c.delay_hit = None;
    });
    assert!(get_vault_status(None).await.unwrap().vault.is_some());
}

#[tokio::test]
async fn other_chain_rpc_stops_preview_and_execute_after_one_chain_id_call() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-chain-once");
    let deposit = VaultAction::Deposit { vault: vault_str(), amount_usdc: "0.5".into() };
    let p = e.preview(&deposit).await;
    assert_eq!(p.status, SimulationStatus::Ok);
    e.set(|c| c.rpc_chain = Some(BASE_MAINNET.chain_id));
    let last_method = || e.state.lock().unwrap().top.last().unwrap()["method"].clone();

    let before = e.state.lock().unwrap().calls;
    let blocked = e.preview(&deposit).await;
    assert_eq!((blocked.status, blocked.error_code), (SimulationStatus::Failed, Some("CHAIN_ID")));
    assert_eq!(e.state.lock().unwrap().calls, before + 1);
    assert_eq!(last_method(), "eth_chainId");

    let before = e.state.lock().unwrap().calls;
    let err = execute_vault_action("pw".into(), deposit, e.chain_id, 0, p.review_id, p.fee_ceiling_wei, None, None)
        .await
        .unwrap_err();
    assert!(err.msg.contains("CHAIN_ID"), "{}", err.msg);
    assert_eq!(e.state.lock().unwrap().calls, before + 1);
    assert_eq!(last_method(), "eth_chainId");
    assert_eq!(e.sent(), 0);
}

#[tokio::test]
async fn tampered_multicall_code_blocks_status_preview_and_execute() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-mc3-code");
    connect_vault(vault_str(), e.chain_id).await.unwrap();
    let deposit = VaultAction::Deposit { vault: vault_str(), amount_usdc: "0.5".into() };
    let p = e.preview(&deposit).await;
    assert_eq!(p.status, SimulationStatus::Ok);
    let mut tampered = MULTICALL3_CODE.to_vec();
    tampered[7] ^= 0x80;
    e.set(|c| c.mc3_code = Some(hex::encode_prefixed(&tampered)));
    crate::rpc_pool::invalidate_all();

    let err = get_vault_status(None).await.unwrap_err();
    assert!(err.contains("MULTICALL_CODE"), "{err}");
    let blocked = e.preview(&deposit).await;
    assert_eq!((blocked.error_code, blocked.review_id), (Some("MULTICALL_CODE"), None));
    let err = execute_vault_action("pw".into(), deposit, e.chain_id, 0, p.review_id, p.fee_ceiling_wei, None, None)
        .await
        .unwrap_err();
    assert!(err.msg.contains("MULTICALL_CODE"), "{}", err.msg);
    assert_eq!(e.sent(), 0);
    let err = build_vault_owner_calldata(VaultOwnerAction::Pause, None, e.chain_id).await.unwrap_err();
    assert!(err.contains("MULTICALL_CODE"), "{err}");
}

#[tokio::test]
async fn non_vault_contract_still_reports_not_kura_vault_when_the_batch_reverts() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-revert-batch");
    // TOKEN 은 코드가 있지만 금고 함수가 없어 묶음 안의 호출이 리버트한다.
    let action = VaultAction::Pause { vault: TOKEN.to_string() };
    let p = e.preview(&action).await;
    assert_eq!((p.status, p.error_code), (SimulationStatus::Mismatch, Some("NOT_KURA_VAULT")));
    let err = connect_vault(TOKEN.to_string(), e.chain_id).await.unwrap_err();
    assert!(err.contains("NOT_KURA_VAULT"), "{err}");
    // 저장된 연결 기록이 비금고 컨트랙트를 가리켜도 상태 조회가 NOT_KURA_VAULT 로 구분해 해제를 허용한다.
    storage::save_record(&e.owner(), e.chain_id, storage::VaultRecord::new(TOKEN, factory(), 1)).unwrap();
    let err = get_vault_status(None).await.unwrap_err();
    assert!(err.contains("NOT_KURA_VAULT"), "{err}");
}

#[tokio::test]
async fn emergency_withdraw_to_lookalike_requires_address_confirmation() {
    let _serial = TEST_GATE.lock().await;
    let e = env("vault-withdraw-similar");
    let external = "0x1234567890abcdef1234567890abcdef12345678";
    let lookalike = "0x1234567890abcdef1234567890abcdef12345679";
    crate::history::log_attempt("USDC", external, "1", "sent", &format!("0x{}", "22".repeat(32)));

    let action = VaultAction::EmergencyWithdraw {
        vault: vault_str(),
        asset: WithdrawAsset::Usdc,
        to: lookalike.into(),
        amount: "0.25".into(),
    };
    let p = e.preview(&action).await;
    assert_eq!(p.status, SimulationStatus::Ok);
    let exec = |confirmed| {
        execute_vault_action(
            "pw".into(),
            action.clone(),
            e.chain_id,
            0,
            p.review_id.clone(),
            p.fee_ceiling_wei.clone(),
            None,
            confirmed,
        )
    };
    assert_eq!(exec(None).await.unwrap_err().msg, "ADDRESS_CONFIRMATION_REQUIRED");
    assert_eq!(exec(Some(false)).await.unwrap_err().msg, "ADDRESS_CONFIRMATION_REQUIRED");
    assert_eq!(e.sent(), 0);
    exec(Some(true)).await.unwrap();
    assert_eq!(e.sent(), 1);
}
