use super::{auto_lock_secs, session_signer, within_auto_limit, NEEDS_PASSWORD};
use crate::{
    chain::{active_chain, with_pinned_chain},
    finance::{FinanceOp, FinancePermit, FINANCE_GATE},
    history::{corpus::GuardScope, guard::normalize_resource_url},
    ipc::{
        self,
        agent_gate::{self, AgentContext, Mode},
        risk::{self, RiskReport},
        PaymentRequest, PaymentResult,
    },
    limits::parse_usdc_nonneg,
    notify::{auto_pay_notice, show_notification},
    policy::{normalize_evm_address, origin_is_idn, TrustedSeller, KIND_TRANSFER, KIND_X402},
    seal::gate::{checked_settings, VerifiedPolicy, BLOCKED},
    store::now_secs,
    wallet::{identity::current_root_owner, with_pinned_account},
};
use alloy::primitives::U256;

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
    // 프로젝트 예산 경로는 자율 하루 한도 대신 프로젝트 예산이 상한이다.
    let (mode, auto_daily) = if project_route(&req, &agent, &report, idle) {
        (Mode::Project, None)
    } else {
        let registered = matches!(agent.verdict, crate::agents::Verdict::Registered { .. });
        if !registered && crate::agents::fence_active(agent.chain_id, &agent.owner) {
            return Err(NEEDS_PASSWORD.into());
        }
        let auto_daily = auto_route(&req, &report, &policy, &agent)?;
        (Mode::Auto { auto_daily }, Some(auto_daily))
    };

    let guard = ipc::begin_approval(&permit, &req)?;
    let hold = match agent_gate::reserve(&req, &agent, mode).await {
        Ok(hold) => hold,
        Err(e) => return ipc::finish_approval(&permit, &req, Err(e)),
    };
    let tag = agent.tag(&req);
    let outcome =
        ipc::execute_payment(&permit, &req, &keys, &policy, None, tag.as_ref(), auto_daily).await;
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

/// 전역 자율 한도 경로의 입력. 모두 검증된 봉인 정책과 같은 시점의 장부에서 읽는다.
pub(super) struct AutoFacts<'a> {
    pub req: &'a PaymentRequest,
    pub report: &'a RiskReport,
    pub amount: U256,
    pub per_tx: U256,
    pub daily: U256,
    pub spent_today: U256,
    pub trusted: &'a [String],
    pub sellers: &'a [TrustedSeller],
    pub trusted_only: bool,
    /// 위임장이 없으면 None, 있으면 그 판의 자율 건당 한도(최소 단위).
    pub mandate_auto: Option<Option<&'a str>>,
}

/// 허용 목록 대조. x402는 정규화 origin과 수취 주소 쌍, 송금은 받는 주소로 본다.
/// 국제화 도메인은 생김새로 속일 수 있어 자율 승인 대상에서 뺀다(`Err`).
pub(super) fn trusted_match(
    req: &PaymentRequest,
    trusted: &[String],
    sellers: &[TrustedSeller],
) -> Result<bool, ()> {
    let pay_to = normalize_evm_address(&req.to).map_err(|_| ())?;
    match req.kind.as_str() {
        KIND_X402 => {
            let (origin, _) = normalize_resource_url(&req.resource).map_err(|_| ())?;
            if origin_is_idn(&origin) {
                return Err(());
            }
            Ok(sellers
                .binary_search(&TrustedSeller { origin, pay_to })
                .is_ok())
        }
        KIND_TRANSFER => Ok(trusted.binary_search(&pay_to).is_ok()),
        _ => Err(()),
    }
}

/// 전역 자율 한도 경로를 판정한다(순수). 통과하면 장부 예약에 쓸 자율 하루 한도를 돌려준다.
pub(super) fn decide_auto_route(f: &AutoFacts<'_>) -> Result<U256, ()> {
    let req = f.req;
    if ipc::agent_contradicts(req.agent.as_ref())
        || !matches!(req.kind.as_str(), KIND_X402 | KIND_TRANSFER)
        || req.token != "USDC"
        || f.per_tx.is_zero()
        || f.daily.is_zero()
    {
        return Err(());
    }
    let matched = trusted_match(req, f.trusted, f.sellers)?;
    let per_tx = match f.mandate_auto {
        // AI 예산이 있으면 그 판이 자율 건당 한도를 따로 허락하고 허용 판매자일 때만 자율 승인한다.
        Some(ai) => {
            let ai = ai
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&v| v > 0)
                .ok_or(())?;
            if !matched {
                return Err(());
            }
            f.per_tx.min(U256::from(ai))
        }
        None if f.trusted_only && !matched => return Err(()),
        None => f.per_tx,
    };
    if risk::holds_autopay_for(f.report, matched)
        || !within_auto_limit(&req.token, f.amount, per_tx)
        || f.spent_today.saturating_add(f.amount) > f.daily
    {
        return Err(());
    }
    Ok(f.daily)
}

fn auto_route(
    req: &PaymentRequest,
    report: &RiskReport,
    policy: &VerifiedPolicy,
    agent: &AgentContext,
) -> Result<U256, String> {
    let dec = active_chain().usdc_decimals;
    let per_tx = parse_usdc_nonneg(&policy.limits.auto_approve_usdc, dec).map_err(|_| BLOCKED)?;
    let daily = parse_usdc_nonneg(&policy.limits.auto_daily_usdc, dec).map_err(|_| BLOCKED)?;
    if req.token != "USDC" || per_tx.is_zero() || daily.is_zero() {
        return Err(NEEDS_PASSWORD.into());
    }
    let facts = AutoFacts {
        req,
        report,
        amount: parse_usdc_nonneg(&req.amount, dec)?,
        per_tx,
        daily,
        spent_today: crate::limits::auto_spent_today(policy.chain_id, &policy.owner)?,
        trusted: &policy.trusted,
        sellers: &policy.trusted_sellers,
        trusted_only: policy.auto_trusted_only,
        mandate_auto: agent.mandate.as_ref().map(|m| m.body.auto_per_tx.as_deref()),
    };
    decide_auto_route(&facts).map_err(|()| NEEDS_PASSWORD.into())
}
