use super::{auto_lock_secs, session_signer, within_auto_limit, NEEDS_PASSWORD};
use crate::{
    agents::Verdict,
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
    policy::{
        normalize_evm_address, origin_is_idn, TrustedSeller, KIND_TRANSFER, KIND_X402,
        WORKER_AGENT_ID,
    },
    seal::gate::{checked_settings, VerifiedPolicy, BLOCKED},
    store::now_secs,
    wallet::{identity::current_root_owner, protection::VerifiedSigners, with_pinned_account},
};
use alloy::primitives::U256;

#[tauri::command]
pub(crate) async fn auto_approve_payment(id: String) -> Result<PaymentResult, String> {
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::AutoApproval)
        .map_err(|e| e.user_message())?;
    let settings = checked_settings()?;
    let req = ipc::visible_pending_for_approval(&id)?;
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
    // 워커 키 서명 요청은 무인 플래그가 꺼져 있어도 규칙 무결성·일시정지 관문을 우회할 수 없다.
    if matches!(&agent.verdict, Verdict::Registered { id, .. } if id == WORKER_AGENT_ID) {
        match crate::worker::check_rules_gate() {
            crate::worker::WorkerRulesGate::Ok => {}
            crate::worker::WorkerRulesGate::Paused(_) => return Err(NEEDS_PASSWORD.into()),
            crate::worker::WorkerRulesGate::Blocked(reason) => return Err(reason),
        }
    }
    let route = route(&req, &agent, &report, &policy, idle)?;
    let mut result = commit(permit, &req, &keys, &policy, &agent, route)
        .await
        .map_err(|e| match e {
            Commit::Begin(e) | Commit::Failed { reason: e, .. } => e,
        })?;
    result.x402 = None;
    Ok(result)
}

/// 프로젝트 예산 경로 또는 전역 자율 한도 경로를 고른다. 둘 다 아니면 사람 승인 신호를 돌려준다.
pub(super) fn route(
    req: &PaymentRequest,
    agent: &AgentContext,
    report: &RiskReport,
    policy: &VerifiedPolicy,
    idle: u64,
) -> Result<(Mode, Option<U256>), String> {
    // 프로젝트 예산 경로는 자율 하루 한도 대신 프로젝트 예산이 상한이다.
    // 열린 프로젝트 예산이 있는데 조건을 못 맞추면 전역 자율로 우회하지 않고 사람 승인을 요구한다.
    match project_route(req, agent, report, idle) {
        ProjectRoute::Covered => Ok((Mode::Project, None)),
        ProjectRoute::HoldForHuman => Err(NEEDS_PASSWORD.into()),
        ProjectRoute::None => {
            let registered = matches!(agent.verdict, Verdict::Registered { .. });
            if !registered && crate::agents::fence_active(agent.chain_id, &agent.owner) {
                return Err(NEEDS_PASSWORD.into());
            }
            let auto_daily = auto_route(req, report, policy, agent)?;
            Ok((Mode::Auto { auto_daily }, Some(auto_daily)))
        }
    }
}

pub(super) enum Commit {
    /// 승인 시작 전 거절. 요청과 시도 기록은 그대로다.
    Begin(String),
    /// 예약·실행 실패. `logged`는 하위 경로가 차단 내역을 이미 남겼는지 여부다.
    Failed { reason: String, logged: bool },
}

/// 실행 경로가 차단 내역을 남기지 않고 되돌리는 사유(사전 검증·시뮬레이션·자율 전환·인가 미공개).
fn is_unlogged_exec_failure(reason: &str) -> bool {
    reason == NEEDS_PASSWORD
        || reason.starts_with("SIMULATION_BLOCKED")
        || reason == BLOCKED
        || reason == "AUTHORIZATION_NOT_RELEASED"
}

/// 승인 시작부터 결과 전달·예약 확정·알림까지. 자율 승인과 무인 처리가 같은 경로를 쓴다.
pub(super) async fn commit(
    permit: FinancePermit<'_>,
    req: &PaymentRequest,
    keys: &VerifiedSigners,
    policy: &VerifiedPolicy,
    agent: &AgentContext,
    (mode, auto_daily): (Mode, Option<U256>),
) -> Result<PaymentResult, Commit> {
    let guard = ipc::begin_approval(&permit, req).map_err(Commit::Begin)?;
    let tag = agent.tag(req);
    let hold = match agent_gate::reserve(req, agent, mode).await {
        Ok(hold) => hold,
        Err(err) => {
            let blocked_tag = tag.as_ref().map(|t| {
                if err.outside_mandate {
                    t.clone()
                } else {
                    t.without_mandate()
                }
            });
            let logged = err.message != NEEDS_PASSWORD;
            crate::x402::log_request_blocked(req, &err.message, blocked_tag.as_ref());
            return ipc::finish_approval(&permit, req, Err(err.message)).map_err(|reason| {
                Commit::Failed { reason, logged }
            });
        }
    };
    let outcome =
        ipc::execute_payment(&permit, req, keys, policy, None, tag.as_ref(), auto_daily).await;
    let link = agent_gate::link_of(&outcome);
    let finished = ipc::finish_approval(&permit, req, outcome);
    agent_gate::settle(hold, link).await;
    let result = finished.map_err(|reason| Commit::Failed {
        logged: !is_unlogged_exec_failure(&reason),
        reason,
    })?;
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
    Ok(result)
}

enum ProjectRoute {
    Covered,
    HoldForHuman,
    None,
}

/// 열린 프로젝트 예산이 이 결제를 덮는지 장부 사본으로 미리 본다(예약은 승인 직전에 다시 확인한다).
/// 같은 판매자 연속 결제(`Rapid`)만 예외로 두고, 열린 프로젝트가 있는데 조건을 못 맞추면 전역 자율로 내리지 않고 사람에게 넘긴다.
fn project_route(
    req: &PaymentRequest,
    agent: &AgentContext,
    report: &RiskReport,
    idle: u64,
) -> ProjectRoute {
    let Some(facts) = agent.facts(req) else {
        return ProjectRoute::None;
    };
    if !crate::policy::project_ok(facts.project) || !crate::project::is_project_payment(&facts) {
        return ProjectRoute::None;
    }
    let Ok(o) = crate::agent_spend::snapshot(&agent.owner, agent.chain_id) else {
        return ProjectRoute::HoldForHuman;
    };
    let key = crate::project::project_key(facts.agent, facts.from, facts.project);
    let session = crate::project::session_tag();
    let Some(p) = o
        .projects
        .get(&key)
        .filter(|p| crate::project::is_open(p, now_secs(), idle, &session))
    else {
        return ProjectRoute::None;
    };
    if crate::project::risks_allow(&report.risks)
        && !ipc::agent_contradicts(req.agent.as_ref())
        && crate::project::auto_covers(p, &facts)
    {
        ProjectRoute::Covered
    } else {
        ProjectRoute::HoldForHuman
    }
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

/// 전역 USDC 한도와 자율 한도를 합쳐 런타임 실효 자율 상한을 계산한다.
/// 전역 한도가 0(테스트넷 무제한)이거나 자율 한도가 0이면 자율 결제를 허용하지 않는다.
pub(super) fn effective_auto_caps(
    single_usdc: U256,
    daily_usdc: U256,
    per_tx: U256,
    daily: U256,
) -> Option<(U256, U256)> {
    if single_usdc.is_zero() || daily_usdc.is_zero() || per_tx.is_zero() || daily.is_zero() {
        return None;
    }
    Some((per_tx.min(single_usdc), daily.min(daily_usdc)))
}

fn auto_route(
    req: &PaymentRequest,
    report: &RiskReport,
    policy: &VerifiedPolicy,
    agent: &AgentContext,
) -> Result<U256, String> {
    let dec = active_chain().usdc_decimals;
    let single_usdc = parse_usdc_nonneg(&policy.limits.single_usdc, dec).map_err(|_| BLOCKED)?;
    let daily_usdc = parse_usdc_nonneg(&policy.limits.daily_usdc, dec).map_err(|_| BLOCKED)?;
    let per_tx = parse_usdc_nonneg(&policy.limits.auto_approve_usdc, dec).map_err(|_| BLOCKED)?;
    let daily = parse_usdc_nonneg(&policy.limits.auto_daily_usdc, dec).map_err(|_| BLOCKED)?;
    let Some((per_tx, daily)) = (req.token == "USDC")
        .then(|| effective_auto_caps(single_usdc, daily_usdc, per_tx, daily))
        .flatten()
    else {
        return Err(NEEDS_PASSWORD.into());
    };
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
        mandate_auto: agent
            .mandate
            .as_ref()
            .map(|m| m.body.auto_per_tx.as_deref()),
    };
    decide_auto_route(&facts).map_err(|()| NEEDS_PASSWORD.into())
}
