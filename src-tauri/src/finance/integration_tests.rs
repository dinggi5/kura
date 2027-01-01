use super::*;
use crate::chain::{active_chain, with_pinned_chain, BASE_MAINNET};
use crate::limits::{self, ledger::Reservation};
use crate::policy::WalletOwner;
use crate::store::test_dir;
use crate::wallet::identity::current_root_owner;
use crate::{settings, trusted, wallet};
use alloy::primitives::U256;
use std::fs;

const A: &str = "test test test test test test test test test test test junk";
const B: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const PAYEE: &str = "0x1111111111111111111111111111111111111111";

fn import(phrase: &str) -> WalletOwner {
    wallet::import_wallet("pw".into(), phrase.into()).unwrap();
    current_root_owner().unwrap()
}

async fn reserve(owner: &WalletOwner, units: u64) -> Reservation {
    let permit = FINANCE_GATE.try_enter(ManualSend).unwrap();
    limits::reserve_spend(
        &permit,
        owner,
        "USDC",
        U256::from(units * 1_000_000),
        U256::MAX,
        U256::MAX,
        6,
        None,
    )
    .await
    .inspect(|res| {
        // 실제 결제처럼 내역에도 남겨 다른 시드가 장부를 다시 쓴 뒤에도 다시 셀 수 있게 한다.
        let from = wallet::read_encrypted().unwrap().active_account().address;
        crate::history::log_signed(&from, "USDC", PAYEE, &units.to_string(), "0x01", res)
            .unwrap();
    })
    .unwrap()
}

fn today() -> U256 {
    let view = serde_json::to_value(limits::get_today_spend().unwrap()).unwrap();
    limits::parse_usdc_nonneg(view["usdc"].as_str().unwrap(), 6).unwrap()
}

fn assert_reset(owner: &WalletOwner) {
    let settings = settings::read_settings();
    assert!(settings.wallet_owner_matches(owner));
    assert!(settings.auto_trusted_only);
    assert_eq!(settings.auto_approve_usdc, "0");
    assert_eq!(settings.auto_daily_usdc, "0");
    assert_eq!(settings.limits_by_chain.len(), 2);
    assert!(settings
        .limits_by_chain
        .values()
        .all(|l| l.auto_approve_usdc == "0" && l.auto_daily_usdc == "0"));
}

#[tokio::test]
async fn accounts_share_policy_but_seeds_keep_separate_ledgers_and_trust() {
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("seed-switch");
    let path = dir.0.join("wallet.enc");
    assert!(limits::get_today_spend().is_err());
    let a = import(A);
    let chain = active_chain().chain_id;
    let mut form = settings::read_settings();
    form.wallet_owner = Some(PAYEE.into());
    settings::set_settings(form, Some("pw".into())).unwrap();
    let mut form = settings::get_settings();
    assert!(form.wallet_owner_matches(&a));
    form.auto_trusted_only = false;
    form.auto_approve_usdc = "2".into();
    form.auto_daily_usdc = "4".into();
    for limit in form.limits_by_chain.values_mut() {
        limit.auto_approve_usdc = "2".into();
        limit.auto_daily_usdc = "4".into();
    }
    settings::set_settings(form, Some("pw".into())).unwrap();
    let stale = settings::read_settings();
    assert!(stale.wallet_owner_matches(&a));
    assert!(!stale.auto_trusted_only);
    assert!(stale
        .limits_by_chain
        .values()
        .all(|l| l.auto_approve_usdc == "2"));
    let first = reserve(&a, 1).await;
    trusted::trust_addr_for_owner(chain, &a, PAYEE).unwrap();
    wallet::add_account("pw".into()).unwrap();
    assert_eq!(wallet::active_account_index(), 1);
    assert_eq!(current_root_owner().unwrap(), a);
    assert_eq!(today(), first.amount);
    assert!(trusted::is_trusted(PAYEE));
    let second = reserve(&a, 2).await;
    wallet::switch_account(0).unwrap();
    assert_eq!(today(), first.amount + second.amount);
    assert!(trusted::is_trusted(PAYEE));

    fs::remove_file(&path).unwrap();
    let b = import(B);
    assert_ne!(a, b);
    assert_reset(&b);
    assert_eq!(today(), U256::ZERO);
    assert!(!trusted::is_trusted(PAYEE));
    assert!(settings::save_settings_edit(
        settings::SettingsEdit {
            form: stale,
            changed: vec!["wallet_owner".into(), "auto_approve_usdc".into()],
            base_chain_id: chain,
        },
        Some("pw".into())
    )
    .is_err());
    assert_reset(&b);
    let other = reserve(&b, 4).await;
    assert_eq!(today(), other.amount);

    fs::remove_file(&path).unwrap();
    assert_eq!(import(A), a);
    assert_reset(&a);
    // 다른 시드가 장부 기준점을 다시 썼으므로 돌아온 시드는 모든 계정의 내역으로 다시 센다.
    wallet::add_account("pw".into()).unwrap();
    wallet::switch_account(0).unwrap();
    assert_eq!(today(), first.amount + second.amount);
    assert!(trusted::is_trusted(PAYEE));
    assert_ne!(chain, BASE_MAINNET.chain_id);
    with_pinned_chain(BASE_MAINNET.chain_id, async {
        assert_eq!(today(), U256::ZERO);
        limits::refund_reservation(&first).await.unwrap();
    })
    .await;
    assert_eq!(today(), second.amount);
}

#[tokio::test]
async fn operations_exclude_commands_and_exit_but_allow_managed_preferences() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("finance-commands");
    wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    settings::bind_wallet_owner_and_reset_auto(&owner).unwrap();
    for op in [
        ManualSend,
        ManualApproval,
        AutoApproval,
        Vault,
        WalletMutation,
        Install,
    ] {
        let permit = FINANCE_GATE.try_enter(op).unwrap();
        assert!(crate::appwin::close_blocked());
        assert_eq!(crate::transfer::is_sending(), op == ManualSend);
        assert_eq!(crate::update::is_installing(), op == Install);
        assert_eq!(FINANCE_GATE.try_begin_exit(), Err(GateError::Busy(op)));
        for other in [
            ManualSend,
            ManualApproval,
            AutoApproval,
            Vault,
            WalletMutation,
            Install,
        ] {
            assert_eq!(
                FINANCE_GATE.try_enter(other).err(),
                Some(GateError::Busy(op))
            );
        }
        let busy = GateError::Busy(op).user_message();
        assert_eq!(wallet::mark_backed_up(), Err(busy.clone()));
        assert_eq!(
            settings::set_settings(settings::read_settings(), None),
            Err(busy.clone())
        );
        assert_eq!(
            crate::ipc::approve_payment(
                "1".into(),
                "pw".into(),
                None,
                None,
                None,
                None,
                None,
                None
            )
            .await
            .err(),
            Some(busy.clone())
        );
        assert_eq!(
            crate::session::auto_approve_payment("1".into()).await.err(),
            Some(busy)
        );
        settings::set_auto_check_update(true).unwrap();
        assert!(settings::read_settings().wallet_owner_matches(&owner));
        drop(permit);
        assert!(!crate::appwin::close_blocked());
    }
}

#[test]
fn corrupt_settings_and_wallet_are_never_treated_as_bound() {
    let _serial = TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("broken-binding");
    let mut w = wallet::fixture_wallet();
    let owner = current_root_owner().unwrap();
    let path = dir.0.join("settings.json");
    fs::write(&path, "{").unwrap();
    settings::bind_wallet_owner_and_reset_auto(&owner).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
    assert!(!settings::read_settings().wallet_owner_matches(&owner));
    w.address = PAYEE.into();
    crate::store::write_json(dir.0.join("wallet.enc"), &w).unwrap();
    assert!(wallet::unlock_signer("pw").is_err());
    assert!(wallet::reveal_mnemonic("pw".into()).is_err());
    assert!(wallet::add_account("pw".into()).is_err());
    fs::write(dir.0.join("wallet.enc"), "{").unwrap();
    assert!(limits::get_today_spend().is_err());
    assert!(trusted::get_trusted_addrs().addrs.is_empty());
    assert!(!trusted::is_trusted(PAYEE));
}

#[tokio::test]
async fn x402_invalidation_refunds_only_before_history_commit() {
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("x402-epochs");
    wallet::fixture_wallet();
    let _rpc = crate::simulate::tests::payment_rpc(|_| None);
    let keys = wallet::unlock_verified("pw").unwrap();
    let policy = crate::seal::gate::VerifiedPolicy::for_payment(&keys).unwrap();
    let req: crate::ipc::PaymentRequest = serde_json::from_value(serde_json::json!({
        "id":"12345", "token":"USDC", "to":PAYEE, "amount":"1", "memo":"",
        "created":crate::store::now_secs(), "kind":"x402", "resource":"https://shop.example/pay",
        "taint_checked":true, "tainted_from":"", "from":keys.payment.address(), "chain_id":policy.chain_id
    })).unwrap();
    crate::store::write_json(_dir.0.join("payment_request.json"), &req).unwrap();
    let stale = FINANCE_GATE.try_enter(AutoApproval).unwrap();
    FINANCE_GATE.bump_session_epoch();
    let result = crate::x402::do_sign_x402(&stale, &policy, &keys.payment, &req).await;
    assert!(result.is_err());
    assert_eq!(today(), U256::ZERO);
    drop(stale);
    crate::session::unlock_for_test().unwrap();
    let permit = FINANCE_GATE.try_enter(AutoApproval).unwrap();
    let signed = crate::x402::do_sign_x402(&permit, &policy, &keys.payment, &req)
        .await
        .unwrap();
    FINANCE_GATE.bump_session_epoch();
    let result = crate::ipc::PaymentResult {
        id: req.id.clone(),
        status: "approved".into(),
        detail: String::new(),
        tx_hash: String::new(),
        x402: Some(signed),
    };
    assert!(crate::ipc::finish_approval(&permit, &req, Ok(result)).is_err());
    assert_eq!(today(), U256::from(1_000_000));
    assert!(crate::policy::read_attempt_at(&_dir.0, &req.id)
        .unwrap()
        .unwrap()
        .x402
        .is_none());
}

#[test]
fn protected_edits_need_keys_and_never_countersign_disk_changes() {
    let _serial = TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("sealed-settings");
    wallet::fixture_wallet();
    crate::session::clear();
    let before = || ["settings.json", "seal.json"].map(|name| fs::read(dir.0.join(name)).unwrap());
    let original = before();
    let mut form = settings::get_settings();
    form.notify_auto = !form.notify_auto;
    let edit = || settings::SettingsEdit {
        form: form.clone(),
        changed: vec!["notify_auto".into()],
        base_chain_id: form.chain_id,
    };
    assert_eq!(
        settings::set_settings(form.clone(), None).unwrap_err(),
        "SEAL_NEEDS_UNLOCK"
    );
    assert_eq!(
        settings::save_settings_edit(edit(), None).unwrap_err(),
        "SEAL_NEEDS_UNLOCK"
    );
    assert!(settings::save_settings_edit(edit(), Some("wrong".into())).is_err());
    assert_eq!(before(), original);
    let epoch = FINANCE_GATE.policy_epoch();
    settings::save_settings_edit(edit(), Some("pw".into())).unwrap();
    assert!(FINANCE_GATE.policy_epoch() > epoch);
    assert!(!crate::seal::commands::seal_check().blocked);
    let mut disk = settings::read_settings();
    assert_eq!(disk.notify_auto, form.notify_auto);
    disk.rpc_url = "https://unreviewed.invalid".into();
    settings::save_settings(&disk).unwrap();
    let tampered = before();
    assert_eq!(
        settings::save_settings_edit(edit(), Some("pw".into())).unwrap_err(),
        "SEAL_BLOCKED"
    );
    assert!(settings::set_auto_check_update(true).is_err());
    assert_eq!(before(), tampered);
    assert!(FINANCE_GATE.seal_blocked());
}

#[tokio::test]
async fn manual_x402_binds_preview_review_history_and_trust_to_account_zero() {
    use crate::{
        ipc,
        seal::commands::seal_check,
        simulate::{preview, tests::payment_rpc},
        store,
    };
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("approved-review");
    wallet::fixture_wallet();
    wallet::add_account("pw".into()).unwrap();
    let _rpc = payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        assert!(!r.to_string().contains("signature"));
        None
    });
    let account = wallet::active_account().unwrap();
    assert_eq!(account.index, 1);
    let chain = active_chain().chain_id;
    let mut to = account.address.clone();
    let last = if to.ends_with('0') { "1" } else { "0" };
    to.replace_range(41.., last);
    let resource = "https://merchant.example/cart/?key=private";
    let path = dir.0.join("payment_request.json");
    let mut req = serde_json::json!({
        "id":"825", "kind":"x402","token":"USDC","amount":"0.25","to":to,
        "from":account.address, "account":1, "chain_id":chain, "memo":"item",
        "created":store::now_secs(),"resource":resource, "taint_checked":true,"tainted_from":""
    });
    store::write_json(path.clone(), &req).unwrap();
    crate::session::unlock_for_test().unwrap();
    let report = ipc::risk::payment_risks("825".into()).unwrap();
    assert_eq!(report.request_digest.len(), 64);
    let preview = preview::preview_payment("825".into(), Some(report.request_digest.clone()))
        .await
        .unwrap();
    assert_eq!(preview.status, crate::simulate::SimulationStatus::Ok);
    let approve = |confirmed| {
        ipc::approve_payment(
            "825".into(),
            "pw".into(),
            Some(report.review_id.clone()),
            confirmed,
            None,
            None,
            None,
            Some(true),
        )
    };
    assert_eq!(
        approve(None).await.err().unwrap(),
        "ADDRESS_CONFIRMATION_REQUIRED"
    );
    req["amount"] = "0.26".into();
    store::write_json(path.clone(), &req).unwrap();
    assert_eq!(approve(Some(true)).await.err().unwrap(), "REVIEW_CHANGED");
    assert_eq!(
        preview::preview_payment("825".into(), Some(report.request_digest))
            .await
            .unwrap_err(),
        "REVIEW_CHANGED"
    );
    req["amount"] = "0.25".into();
    store::write_json(path, &req).unwrap();
    let session = FINANCE_GATE.session_epoch();
    let result = approve(Some(true)).await.unwrap();
    assert!(result.x402.is_none());
    let (origin, _) = crate::history::guard::normalize_resource_url(resource).unwrap();
    let row = crate::history::get_history(None).unwrap().remove(0);
    assert_eq!(
        (row.origin, row.target_hash),
        crate::history::guard::normalize_resource_url(resource).unwrap()
    );
    // x402 허용은 주소가 아니라 origin·수취 주소 쌍으로만 들어가고, 넓힌 즉시 기존 자율 세션을 끝낸다.
    assert!(!trusted::is_trusted(&to));
    assert!(trusted::is_trusted_seller(resource.into(), to.clone()));
    assert!(!trusted::is_trusted_seller("https://other.example/x".into(), to.clone()));
    assert_ne!(FINANCE_GATE.session_epoch(), session);
    assert_eq!(
        serde_json::to_value(crate::session::session_status()).unwrap()["unlocked"],
        false
    );
    let listed = trusted::get_trusted_addrs();
    assert!(listed.addrs.is_empty());
    assert_eq!(listed.sellers.len(), 1);
    assert!(!seal_check().blocked);
    let remove = |pw: Option<&str>, chain: Option<u64>| {
        trusted::remove_trusted_seller(origin.clone(), to.clone(), pw.map(Into::into), chain)
    };
    assert_eq!(remove(Some("pw"), None).err().unwrap(), crate::seal::STALE);
    assert_eq!(remove(None, Some(chain)).err().unwrap(), "SEAL_NEEDS_UNLOCK");
    let wrong_chain = if chain == 8453 { 84532 } else { 8453 };
    assert_eq!(
        remove(Some("pw"), Some(wrong_chain)).err().unwrap(),
        crate::seal::STALE
    );
    assert!(trusted::is_trusted_seller(resource.into(), to.clone()));
    assert!(remove(Some("pw"), Some(chain)).unwrap().sellers.is_empty());
    assert_eq!(
        remove(Some("pw"), Some(chain)).err().unwrap(),
        crate::seal::STALE
    );
    assert!(!trusted::is_trusted_seller(resource.into(), to.clone()));
    assert!(!seal_check().blocked);
    // 판매자 쌍이 모두 빠지면 봉인도 기존 형식으로 돌아간다.
    let seal: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.0.join("seal.json")).unwrap()).unwrap();
    assert!(seal["snapshot"].get("trusted_sellers").is_none());
}

#[tokio::test]
async fn approval_without_trust_choice_or_with_ineligible_request_adds_nothing() {
    use crate::{ipc, simulate::tests::payment_rpc, store};
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("approval-no-trust");
    let w = wallet::fixture_wallet();
    let _rpc = payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    let chain = active_chain().chain_id;
    let path = dir.0.join("payment_request.json");
    let seal_before = fs::read(dir.0.join("seal.json")).unwrap();
    for (id, choice, amount) in [("901", None, "0.1"), ("902", Some(false), "0.2")] {
        let req = serde_json::json!({
            "id":id, "kind":"x402","token":"USDC","amount":amount,"to":PAYEE,
            "from":w.address, "chain_id":chain, "memo":"", "created":store::now_secs(),
            "resource":format!("https://plain{id}.example/pay"), "taint_checked":true,"tainted_from":""
        });
        store::write_json(path.clone(), &req).unwrap();
        let report = ipc::risk::payment_risks(id.into()).unwrap();
        let result = ipc::approve_payment(
            id.into(),
            "pw".into(),
            Some(report.review_id),
            Some(true),
            None,
            None,
            None,
            choice,
        )
        .await
        .unwrap();
        assert_eq!(result.status, "approved");
        assert!(!trusted::is_trusted(PAYEE));
        assert!(trusted::get_trusted_addrs().sellers.is_empty());
    }
    assert_eq!(fs::read(dir.0.join("seal.json")).unwrap(), seal_before);

    // 출처가 오염됐거나 국제화 도메인이면 허용을 고른 채로는 결제하지 않는다.
    for (id, resource, tainted, amount) in [
        ("903", "https://clean.example/pay", "https://evil.example", "0.3"),
        ("904", "https://xn--80ak6aa92e.com/pay", "", "0.4"),
    ] {
        let req = serde_json::json!({
            "id":id, "kind":"x402","token":"USDC","amount":amount,"to":PAYEE,
            "from":w.address, "chain_id":chain, "memo":"", "created":store::now_secs(),
            "resource":resource, "taint_checked":true,"tainted_from":tainted
        });
        store::write_json(path.clone(), &req).unwrap();
        let report = ipc::risk::payment_risks(id.into()).unwrap();
        let err = ipc::approve_payment(
            id.into(),
            "pw".into(),
            Some(report.review_id),
            Some(true),
            None,
            None,
            None,
            Some(true),
        )
        .await
        .err()
        .unwrap();
        assert!(!err.is_empty());
        assert!(ipc::live_request().is_some_and(|r| r.id == id));
        assert!(trusted::get_trusted_addrs().sellers.is_empty());
    }
    assert_eq!(fs::read(dir.0.join("seal.json")).unwrap(), seal_before);
}

#[tokio::test]
async fn failed_simulations_never_submit_reserve_or_grant_trust() {
    use crate::{
        ipc,
        simulate::tests::{payment_rpc, Reply},
        store, transfer,
    };
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("fail-closed");
    let wallet = wallet::fixture_wallet();
    let _rpc = payment_rpc(|r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        (r["method"] == "eth_chainId").then(|| Reply::Ok("0x1".into()))
    });
    let chain = active_chain().chain_id;
    let to = "0xe843f67ab33ab2625ad3e2143929aba8574c5861";
    let check = crate::similar::check_similar_address(to.into(), chain, 0).unwrap();
    let issue_tok = |token: &str, amount: &str, fee: u64| {
        ipc::review::issue_send_token(ipc::review::SendToken {
            chain_id: chain,
            account: 0,
            token: token.into(),
            normalized_to: to.to_ascii_lowercase(),
            amount: amount.into(),
            address_review_id: check.review_id.clone(),
            fee_ceiling_wei: U256::from(fee),
            policy_epoch: FINANCE_GATE.policy_epoch(),
            wallet_epoch: FINANCE_GATE.wallet_epoch(),
            issued_at: std::time::Instant::now(),
        })
    };
    let stale = transfer::send_eth(
        "pw".into(),
        to.into(),
        "0.001".into(),
        chain,
        0,
        Some("old".into()),
        Some(true),
        Some("1000000".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(stale.msg, "REVIEW_CHANGED");
    // 주소 검사 ID만으로는 송금 검증을 통과할 수 없다.
    let addr_only = transfer::send_eth(
        "pw".into(),
        to.into(),
        "0.001".into(),
        chain,
        0,
        Some(check.review_id.clone()),
        Some(true),
        Some("1000000".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(addr_only.msg, "REVIEW_CHANGED");
    let eth_tok = issue_tok("ETH", "0.001", 1_000_000);
    let usdc_tok = issue_tok("USDC", "1", 1_000_000);
    let eth = transfer::send_eth(
        "pw".into(),
        to.into(),
        "0.001".into(),
        chain,
        0,
        Some(eth_tok),
        None,
        Some("1000000".into()),
    )
    .await
    .unwrap_err();
    let usdc = transfer::send_usdc(
        "pw".into(),
        to.into(),
        "1".into(),
        chain,
        0,
        Some(usdc_tok),
        None,
        Some("1000000".into()),
    )
    .await
    .unwrap_err();
    assert!(eth.msg.starts_with("SIMULATION_BLOCKED: "), "{}", eth.msg);
    assert!(usdc.msg.starts_with("SIMULATION_BLOCKED: "), "{}", usdc.msg);
    let req = serde_json::json!({
        "id":"836","kind":"x402","token":"USDC","amount":"1","to":to,
        "from":wallet.address,"chain_id":chain,"memo":"","created":store::now_secs(),
        "resource":"https://fail.example/pay","taint_checked":true,"tainted_from":""
    });
    store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    let report = ipc::risk::payment_risks("836".into()).unwrap();
    let err = ipc::approve_payment(
        "836".into(),
        "pw".into(),
        Some(report.review_id),
        Some(true),
        None,
        None,
        None,
        Some(true),
    )
    .await
    .err()
    .unwrap();
    assert!(err.starts_with("SIMULATION_BLOCKED: "), "{err}");
    assert_eq!(today(), U256::ZERO);
    let spent = serde_json::to_value(limits::get_today_spend().unwrap()).unwrap();
    assert_eq!(
        limits::parse_eth_nonneg(spent["eth"].as_str().unwrap()).unwrap(),
        U256::ZERO
    );
    assert!(!trusted::is_trusted(to));
    assert!(ipc::live_request().is_some());
    assert!(crate::history::get_history(None)
        .unwrap()
        .iter()
        .all(|row| row.status != "signed"));
}

#[tokio::test]
async fn manual_transfer_never_grants_trust_or_rewrites_the_seal() {
    use crate::{seal, simulate::tests::payment_rpc, transfer};
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("post-submit");
    wallet::fixture_wallet();
    let _rpc = payment_rpc(|_| None);
    let seal_before = fs::read(dir.0.join("seal.json")).unwrap();
    let chain = active_chain().chain_id;
    let to = "0x6d0d156b637f602e04ebb8da964eefd1cfa04c9a";
    let check = crate::similar::check_similar_address(to.into(), chain, 0).unwrap();
    let preview = crate::simulate::preview::preview_send(
        "USDC".into(),
        None,
        to.into(),
        "0.5".into(),
        chain,
        0,
        Some(check.review_id),
    )
    .await
    .unwrap();
    let hash = transfer::send_usdc(
        "pw".into(),
        to.into(),
        "0.5".into(),
        chain,
        0,
        preview.review_id,
        Some(true),
        preview.fee_ceiling_wei,
    )
    .await
    .unwrap();
    assert!(hash.starts_with("0x"));
    assert_eq!(today(), U256::from(500_000));
    // 직접 송금은 받는 주소를 자율 결제 신뢰 목록에 넣지 않는다.
    assert!(!trusted::is_trusted(to));
    assert!(trusted::get_trusted_addrs().addrs.is_empty());
    assert_eq!(fs::read(dir.0.join("seal.json")).unwrap(), seal_before);
    assert!(!FINANCE_GATE.seal_blocked());
    assert_eq!(seal::commands::seal_check().state, seal::diff::SealState::Ok);
}

#[tokio::test]
async fn tampering_during_preflight_stops_signing_and_submission() {
    use crate::{seal, simulate::tests::payment_rpc, transfer};
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("preflight-tamper");
    wallet::fixture_wallet();
    let seal = dir.0.join("seal.json");
    let _rpc = payment_rpc(move |r| {
        if r["method"] == "eth_estimateGas" {
            fs::remove_file(&seal).unwrap();
        }
        assert_ne!(r["method"], "eth_sendRawTransaction");
        None
    });
    let chain = active_chain().chain_id;
    let to = "0x6e06bd966a174b42e710b563faded4bc648debb9";
    let check = crate::similar::check_similar_address(to.into(), chain, 0).unwrap();
    let token = crate::ipc::review::issue_send_token(crate::ipc::review::SendToken {
        chain_id: chain,
        account: 0,
        token: "USDC".into(),
        normalized_to: to.to_ascii_lowercase(),
        amount: "0.1".into(),
        address_review_id: check.review_id,
        fee_ceiling_wei: U256::from(1_000_000u64),
        policy_epoch: FINANCE_GATE.policy_epoch(),
        wallet_epoch: FINANCE_GATE.wallet_epoch(),
        issued_at: std::time::Instant::now(),
    });
    let err = transfer::send_usdc(
        "pw".into(),
        to.into(),
        "0.1".into(),
        chain,
        0,
        Some(token),
        Some(true),
        Some("1000000".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(err.msg, "SEAL_BLOCKED");
    assert_eq!(today(), U256::ZERO);
    assert_eq!(
        seal::commands::seal_check().state,
        seal::diff::SealState::Missing
    );
    assert!(crate::history::get_history(None)
        .unwrap()
        .iter()
        .all(|row| row.status == "failed"));
}

#[tokio::test]
async fn final_fee_must_fit_the_preview_before_any_reservation() {
    use crate::simulate::{
        preview,
        tests::{payment_rpc, Reply},
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("fee-preview");
    wallet::fixture_wallet();
    let expensive = Arc::new(AtomicBool::new(false));
    let price = expensive.clone();
    let _rpc = payment_rpc(move |r| {
        assert_ne!(r["method"], "eth_sendRawTransaction");
        if r["method"] == "eth_maxPriorityFeePerGas" && price.load(Ordering::Relaxed) {
            return Some(Reply::Ok("0x3".into()));
        }
        None
    });
    let chain = active_chain().chain_id;
    let check = crate::similar::check_similar_address(PAYEE.into(), chain, 0).unwrap();
    let preview = preview::preview_send(
        "USDC".into(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        Some(check.review_id),
    )
    .await
    .unwrap();
    let send = |amount: &str, cap: Option<String>| {
        crate::transfer::send_usdc(
            "pw".into(),
            PAYEE.into(),
            amount.into(),
            chain,
            0,
            preview.review_id.clone(),
            Some(true),
            cap,
        )
    };
    // 동일 검토 ID로 더 높은 maxFeeWei를 제출해도 거부된다.
    assert_eq!(
        send("0.5", Some("999999999".into())).await.unwrap_err().msg,
        "REVIEW_CHANGED"
    );
    assert_eq!(
        send("0.6", preview.fee_ceiling_wei.clone())
            .await
            .unwrap_err()
            .msg,
        "REVIEW_CHANGED"
    );
    expensive.store(true, Ordering::Relaxed);
    assert_eq!(
        send("0.5", preview.fee_ceiling_wei.clone())
            .await
            .unwrap_err()
            .msg,
        "REVIEW_CHANGED"
    );
    assert!(!dir.0.join(crate::chain::chain_file("spend")).exists());
    assert!(crate::history::get_history(None).unwrap().is_empty());
}

#[tokio::test]
async fn unexpected_submission_hash_is_unknown_and_keeps_the_reservation() {
    use crate::simulate::tests::{payment_rpc, Reply};
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("submit-hash");
    wallet::fixture_wallet();
    let wrong = alloy::primitives::B256::repeat_byte(1);
    let _rpc = payment_rpc(move |r| {
        (r["method"] == "eth_sendRawTransaction").then(|| Reply::Ok(serde_json::json!(wrong)))
    });
    let chain = active_chain().chain_id;
    let check = crate::similar::check_similar_address(PAYEE.into(), chain, 0).unwrap();
    let preview = crate::simulate::preview::preview_send(
        "USDC".into(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        Some(check.review_id),
    )
    .await
    .unwrap();
    let err = crate::transfer::send_usdc(
        "pw".into(),
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        preview.review_id,
        Some(true),
        preview.fee_ceiling_wei,
    )
    .await
    .unwrap_err();
    assert!(err.msg.contains("HASH_MISMATCH"));
    let row = crate::history::get_history(None).unwrap().remove(0);
    assert_eq!(row.status, "unknown");
    assert_ne!(row.detail, wrong.to_string());
    assert_eq!(today(), U256::from(500_000));
}

#[tokio::test]
async fn approval_checks_fees_and_does_not_persist_rpc_rejection_text() {
    use crate::{
        ipc,
        simulate::tests::{payment_rpc, Reply},
        store,
    };
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("approval-fees");
    let wallet = wallet::fixture_wallet();
    let _rpc = payment_rpc(|r| {
        (r["method"] == "eth_sendRawTransaction")
            .then_some(Reply::Error("execution reverted: private-relay-detail"))
    });
    let id = "32001";
    let req = serde_json::json!({
        "id":id, "kind":"transfer", "token":"USDC", "amount":"0.17", "memo":"",
        "to":"0x236a186663d1b340111a50b6b82d8f854c0374ba", "from":wallet.address,
        "created":store::now_secs(), "chain_id":active_chain().chain_id,
        "taint_checked":true, "tainted_from":""
    });
    store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
    let report = ipc::risk::payment_risks(id.into()).unwrap();
    let review = report.review_id.clone();
    let preview =
        crate::simulate::preview::preview_payment(id.into(), Some(report.request_digest.clone()))
            .await
            .unwrap();
    let preview_id = preview.review_id.clone().unwrap();
    let bound_cap = preview.fee_ceiling_wei.clone().unwrap();
    let approve = |cap: &str, pid: Option<String>| {
        ipc::approve_payment(
            id.into(),
            "pw".into(),
            Some(review.clone()),
            Some(true),
            Some(cap.into()),
            pid,
            None,
            None,
        )
    };
    assert_eq!(
        approve(&bound_cap, None).await.err().unwrap(),
        "REVIEW_CHANGED"
    );
    assert_eq!(
        approve("462016", Some(preview_id.clone()))
            .await
            .err()
            .unwrap(),
        "REVIEW_CHANGED"
    );
    assert_eq!(
        approve("999999", Some(preview_id.clone()))
            .await
            .err()
            .unwrap(),
        "REVIEW_CHANGED"
    );
    assert!(crate::history::get_history(None).unwrap().is_empty());
    let error = approve(&bound_cap, Some(preview_id)).await.err().unwrap();
    assert!(!error.contains("private-relay-detail"));
    let row = crate::history::get_history(None).unwrap().remove(0);
    assert_eq!(row.detail, "TRANSFER_FAILED");
    let attempt = crate::policy::read_attempt_at(&dir.0, id).unwrap().unwrap();
    assert_eq!(attempt.detail, "APPROVAL_FAILED");
    assert_eq!(today(), U256::ZERO);
}

#[tokio::test]
async fn preview_send_rejects_stale_address_review_id_changed_during_simulation() {
    use crate::simulate::{preview, tests::payment_rpc};
    let _serial = TEST_GATE.lock().await;
    let dir = test_dir::use_temp("preview-addr-race");
    let w = wallet::fixture_wallet();
    let chain = active_chain().chain_id;
    let owner = current_root_owner().unwrap();
    let to = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab";
    let similar = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac";
    let check = crate::similar::check_similar_address(to.into(), chain, 0).unwrap();
    assert!(check.matches.is_empty());
    // 시뮬레이션 도중 거래 내역이 바뀌어 주소 검사 결과가 달라지면 REVIEW_CHANGED를 반환한다.
    let hist_path = dir.0.join(crate::chain::chain_file("history"));
    let from = w.address.clone();
    let owner_s = owner.to_string();
    let _rpc = payment_rpc(move |r| {
        if r["method"] == "eth_estimateGas" {
            let entry = crate::history::HistoryEntry {
                ts: crate::store::now_secs(),
                token: "USDC".into(),
                to: similar.into(),
                amount: "1".into(),
                status: "sent".into(),
                detail: "0x1234".into(),
                id: "hist-race-1".into(),
                from: from.clone(),
                spend_owner: Some(owner_s.clone()),
                ..Default::default()
            };
            let _ = crate::store::write_json(hist_path.clone(), &[entry]);
        }
        None
    });
    let err = preview::preview_send(
        "USDC".into(),
        None,
        to.into(),
        "0.5".into(),
        chain,
        0,
        Some(check.review_id),
    )
    .await
    .unwrap_err();
    assert_eq!(err, "REVIEW_CHANGED");
}

#[tokio::test]
async fn rejected_send_with_refund_write_failure_recovers_via_refund_pending() {
    use crate::simulate::{
        preview,
        tests::{payment_rpc, Reply},
    };
    let _serial = TEST_GATE.lock().await;
    let _dir = test_dir::use_temp("refund-pending-recovery");
    wallet::fixture_wallet();
    let _rpc = payment_rpc(|r| {
        if r["method"] == "eth_sendRawTransaction" {
            crate::store::fault::next(crate::store::fault::Fail::NotWritten);
            return Some(Reply::Error("execution reverted: bad"));
        }
        None
    });
    let chain = active_chain().chain_id;
    let check = crate::similar::check_similar_address(PAYEE.into(), chain, 0).unwrap();
    let preview = preview::preview_send(
        "USDC".into(),
        None,
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        Some(check.review_id),
    )
    .await
    .unwrap();
    let err = crate::transfer::send_usdc(
        "pw".into(),
        PAYEE.into(),
        "0.5".into(),
        chain,
        0,
        preview.review_id,
        Some(true),
        preview.fee_ceiling_wei,
    )
    .await
    .unwrap_err();
    assert!(!err.msg.is_empty());
    // 즉시 환불 쓰기 실패 시 failed 대신 refund_pending으로 남고 한도는 아직 차감 상태다.
    let row = crate::history::get_history(None).unwrap().remove(0);
    assert_eq!(row.status, "refund_pending");
    assert_eq!(row.detail, "TRANSFER_FAILED");
    assert!(!row.checked);
    assert_eq!(today(), U256::from(500_000));
    // 후속 확인 작업이 같은 예약 ID로 환불을 재시도하고 failed로 확정한다.
    let fixed = crate::confirm::tick_for_test().await.unwrap();
    assert_eq!(fixed, 1);
    assert_eq!(today(), U256::ZERO);
    let settled = crate::history::get_history(None).unwrap().remove(0);
    assert_eq!(settled.status, "failed");
    assert!(settled.checked);
    assert_eq!(settled.id, row.id);
    // 재실행해도 이중 환불이나 재변경을 일으키지 않는다.
    assert_eq!(crate::confirm::tick_for_test().await.unwrap(), 0);
    assert_eq!(today(), U256::ZERO);
}
