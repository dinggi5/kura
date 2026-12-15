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
    )
    .await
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
    assert_eq!(settings.limits_by_chain.len(), 2);
    assert!(settings
        .limits_by_chain
        .values()
        .all(|l| l.auto_approve_usdc == "0"));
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
    settings::set_settings(form).unwrap();
    let mut form = settings::get_settings();
    assert!(form.wallet_owner_matches(&a));
    form.auto_trusted_only = false;
    form.auto_approve_usdc = "2".into();
    for limit in form.limits_by_chain.values_mut() {
        limit.auto_approve_usdc = "2".into();
    }
    settings::set_settings(form).unwrap();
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
        stale,
        vec!["wallet_owner".into(), "auto_approve_usdc".into()],
        chain
    )
    .is_err());
    assert_reset(&b);
    let other = reserve(&b, 4).await;
    assert_eq!(today(), other.amount);

    fs::remove_file(&path).unwrap();
    assert_eq!(import(A), a);
    assert_reset(&a);
    assert_eq!(today(), first.amount + second.amount);
    assert!(trusted::is_trusted(PAYEE));
    assert_ne!(chain, BASE_MAINNET.chain_id);
    with_pinned_chain(BASE_MAINNET.chain_id, async {
        assert_eq!(today(), U256::ZERO);
        limits::refund_reservation(&first).await;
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
            settings::set_settings(settings::read_settings()),
            Err(busy.clone())
        );
        assert_eq!(
            crate::ipc::approve_payment("1".into(), "pw".into())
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
    let (owner, signer) = wallet::unlock_signer("pw").unwrap();
    let stale = FINANCE_GATE.try_enter(AutoApproval).unwrap();
    FINANCE_GATE.bump_session_epoch();
    let result =
        crate::x402::do_sign_x402(&stale, &owner, true, &signer, PAYEE.into(), "1".into()).await;
    assert!(result.is_err());
    assert_eq!(today(), U256::ZERO);
    drop(stale);

    let permit = FINANCE_GATE.try_enter(AutoApproval).unwrap();
    let signed =
        crate::x402::do_sign_x402(&permit, &owner, true, &signer, PAYEE.into(), "1".into())
            .await
            .unwrap();
    FINANCE_GATE.bump_session_epoch();
    let req: crate::ipc::PaymentRequest = serde_json::from_value(serde_json::json!({
        "id":"12345", "token":"USDC", "to":PAYEE, "amount":"1", "memo":"",
        "created":crate::store::now_secs(), "kind":"x402"
    }))
    .unwrap();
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
