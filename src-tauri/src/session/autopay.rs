use super::{auto_lock_secs, session_signer, within_auto_limit, NEEDS_PASSWORD};
use crate::{
    chain::{active_chain, with_pinned_chain},
    finance::{FinanceOp, FinancePermit, FINANCE_GATE},
    history::corpus::GuardScope,
    ipc::{self, risk, PaymentRequest, PaymentResult},
    limits::parse_usdc_nonneg,
    notify::{auto_pay_notice, show_notification},
    policy::{normalize_evm_address, KIND_TRANSFER, KIND_X402},
    seal::gate::{checked_settings, VerifiedPolicy, BLOCKED},
    store::now_secs,
    wallet::{identity::current_root_owner, with_pinned_account},
};

#[tauri::command]
pub(crate) async fn auto_approve_payment(id: String) -> Result<PaymentResult, String> {
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::AutoApproval)
        .map_err(|e| e.user_message())?;
    let settings = checked_settings()?;
    let req = ipc::pending_for_approval(&id)?;
    let account = ipc::request_account_index(&req);
    with_pinned_chain(
        settings.chain_id,
        with_pinned_account(account, auto_work(permit, req, auto_lock_secs(&settings))),
    )
    .await
}

async fn auto_work(
    permit: FinancePermit<'_>,
    req: PaymentRequest,
    idle: u64,
) -> Result<PaymentResult, String> {
    ipc::ensure_current(&req)?;
    let owner = current_root_owner().map_err(|_| BLOCKED)?;
    let keys = session_signer(&owner, idle).ok_or(NEEDS_PASSWORD)?;
    let policy = VerifiedPolicy::for_payment(&keys)?;
    let scope = GuardScope::active().map_err(|_| BLOCKED)?;
    let report =
        risk::assess_with_policy_epoch(&req, &scope, now_secs(), FINANCE_GATE.policy_epoch());
    if risk::holds_autopay(&report)
        || ipc::agent_contradicts(req.agent.as_ref())
        || !matches!(req.kind.as_str(), KIND_X402 | KIND_TRANSFER)
        || req.token != "USDC"
    {
        return Err(NEEDS_PASSWORD.into());
    }
    let dec = active_chain().usdc_decimals;
    let limit = parse_usdc_nonneg(&policy.limits.auto_approve_usdc, dec).map_err(|_| BLOCKED)?;
    let value = parse_usdc_nonneg(&req.amount, dec)?;
    if !within_auto_limit(&req.token, value, limit)
        || (policy.auto_trusted_only
            && policy
                .trusted
                .binary_search(&normalize_evm_address(&req.to)?)
                .is_err())
    {
        return Err(NEEDS_PASSWORD.into());
    }

    let guard = ipc::begin_approval(&permit, &req)?;
    let outcome = ipc::execute_payment(&permit, &req, &keys, &policy, None).await;
    let mut result = ipc::finish_approval(&permit, &req, outcome)?;
    super::record_activity(permit.session_epoch());
    drop(guard);
    drop(permit);
    if policy.notify_auto && result.status == "approved" {
        let notice = auto_pay_notice(
            &req.kind,
            &req.token,
            &req.amount,
            &req.to,
            &req.resource,
            policy.notify_hide_amount,
        );
        show_notification(&notice.0, &notice.1);
    }
    result.x402 = None;
    Ok(result)
}
