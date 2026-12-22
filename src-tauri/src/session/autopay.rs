use super::{auto_lock_secs, session_signer, within_auto_limit, NEEDS_PASSWORD};
use crate::{
    chain::{active_chain, with_pinned_chain},
    finance::{FinanceOp, FinancePermit, FINANCE_GATE},
    history::corpus::GuardScope,
    ipc::{
        self,
        agent_gate::{self, AgentContext, Mode},
        risk::{self, RiskReport},
        PaymentRequest, PaymentResult,
    },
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
    if crate::limits::is_autopay_recovered(policy.chain_id)? {
        return Err(crate::limits::SPEND_RECOVERED.into());
    }
    let scope = GuardScope::active().map_err(|_| BLOCKED)?;
    let report =
        risk::assess_with_policy_epoch(&req, &scope, now_secs(), FINANCE_GATE.policy_epoch());
    let agent = agent_gate::context(&req).map_err(|e| e.message())?;
    let mode = if project_route(&req, &agent, &report, idle) {
        Mode::Project
    } else {
        let registered = matches!(agent.verdict, crate::agents::Verdict::Registered { .. });
        if !registered && crate::agents::fence_active(agent.chain_id, &agent.owner) {
            return Err(NEEDS_PASSWORD.into());
        }
        global_route(&req, &report, &policy)?;
        Mode::Auto
    };

    let guard = ipc::begin_approval(&permit, &req)?;
    let hold = match agent_gate::reserve(&req, &agent, mode).await {
        Ok(hold) => hold,
        Err(e) => return ipc::finish_approval(&permit, &req, Err(e)),
    };
    let tag = agent.tag(&req);
    let outcome = ipc::execute_payment(&permit, &req, &keys, &policy, None, tag.as_ref()).await;
    let link = agent_gate::link_of(&outcome);
    let finished = ipc::finish_approval(&permit, &req, outcome);
    agent_gate::settle(hold, link).await;
    let mut result = finished?;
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

/// 열린 프로젝트 예산이 이 결제를 덮는지 장부 사본으로 미리 본다(예약은 승인 직전에 다시 확인한다).
/// 같은 판매자 연속 결제(`Rapid`)만 예외로 두고 다른 위험이나 에이전트 신원 모순이 있으면 사람에게 넘긴다.
fn project_route(
    req: &PaymentRequest,
    agent: &AgentContext,
    report: &RiskReport,
    idle: u64,
) -> bool {
    let Some(facts) = agent.facts(req) else {
        return false;
    };
    if !crate::project::risks_allow(&report.risks) || ipc::agent_contradicts(req.agent.as_ref()) {
        return false;
    }
    let Ok(o) = crate::agent_spend::snapshot(&agent.owner, agent.chain_id) else {
        return false;
    };
    let key = crate::project::project_key(facts.agent, facts.from, facts.project);
    let session = crate::project::session_tag();
    o.projects.get(&key).is_some_and(|p| {
        crate::project::is_open(p, now_secs(), idle, &session)
            && crate::project::auto_covers(p, &facts)
    })
}

/// 전역 자율 한도 경로의 조건(위험 없음, USDC, 자율 한도 이내, 신뢰 주소 요건).
fn global_route(
    req: &PaymentRequest,
    report: &RiskReport,
    policy: &VerifiedPolicy,
) -> Result<(), String> {
    if risk::holds_autopay(report)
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
    Ok(())
}
