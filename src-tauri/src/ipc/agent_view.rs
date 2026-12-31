// 승인 창·AI 연결 화면용 에이전트 판정·AI 예산 사용액 조회.

use super::agent_gate::AgentContext;
use super::PaymentRequest;
use crate::agent_spend::{self, decimal, usdc_text, Clock, OwnerAgentSpend};
use crate::agents::{ActiveMandate, Verdict};
use crate::project::{self, project_key};
use alloy::primitives::U256;
use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestAgentView {
    /// "keyless" | "registered" | "unregistered" | "bad".
    pub(crate) verdict: String,
    pub(crate) agent: String,
    pub(crate) project: String,
    /// 이 요청이 속한 프로젝트 예산이 열려 있는지.
    pub(crate) project_open: bool,
    /// 열린 프로젝트의 남은 예산(USDC).
    pub(crate) project_left: Option<String>,
    /// 위임장의 남은 금액(총액·오늘 중 작은 쪽, USDC).
    pub(crate) mandate_left: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentUsage {
    pub(crate) agent: String,
    pub(crate) mandate_id: String,
    pub(crate) used: String,
    pub(crate) used_today: String,
    /// 결말을 모른 채 예산에 잡혀 있는 금액(USDC, 없으면 "0").
    pub(crate) unresolved: String,
}

/// 위임장의 남은 금액(총액 잔액과 오늘 잔액 중 작은 쪽, 최소 단위).
pub(crate) fn mandate_left(
    m: &ActiveMandate,
    o: &OwnerAgentSpend,
    today: u64,
) -> Result<U256, String> {
    if m.stale {
        return Ok(U256::ZERO);
    }
    let (used, used_today) = o
        .mandates
        .get(&m.stem)
        .map_or(Ok((U256::ZERO, U256::ZERO)), |u| u.used(today))?;
    let left = decimal(&m.body.budget)?.saturating_sub(used);
    let daily = decimal(&m.body.daily)?;
    Ok(if daily.is_zero() {
        left
    } else {
        left.min(daily.saturating_sub(used_today))
    })
}

/// 순수 조립(테스트용 주입 가능).
pub(crate) fn request_view(
    req: &PaymentRequest,
    verdict: &Verdict,
    mandate: Option<&ActiveMandate>,
    o: &OwnerAgentSpend,
    env: (Clock, u64, &str, u8),
) -> RequestAgentView {
    let (clock, idle, session, decimals) = env;
    let (name, agent, address) = match verdict {
        Verdict::Keyless => ("keyless", String::new(), String::new()),
        Verdict::BadSig => ("bad", String::new(), String::new()),
        Verdict::Unregistered { id } => ("unregistered", id.clone(), String::new()),
        Verdict::Registered { id, address } => ("registered", id.clone(), address.clone()),
    };
    let open = (!address.is_empty() && crate::policy::project_ok(&req.project))
        .then(|| {
            o.projects
                .get(&project_key(&agent, &req.from, &req.project))
        })
        .flatten()
        .filter(|p| {
            project::is_open(p, clock.now, idle, session)
                && p.agent_address.eq_ignore_ascii_case(&address)
        });
    RequestAgentView {
        verdict: name.into(),
        agent,
        project: req.project.clone(),
        project_open: open.is_some(),
        project_left: open
            .and_then(|p| p.remaining().ok())
            .map(|v| usdc_text(v, decimals)),
        mandate_left: mandate
            .and_then(|m| mandate_left(m, o, clock.today).ok())
            .map(|v| usdc_text(v, decimals)),
    }
}

#[tauri::command]
pub(crate) async fn get_request_agent(id: String) -> Result<RequestAgentView, String> {
    let req = super::visible_pending_for_approval(&id)?;
    let ctx = super::agent_gate::context(&req).map_err(|e| e.message());
    let (verdict, mandate, owner, chain_id) = match ctx {
        Ok(AgentContext {
            verdict,
            mandate,
            owner,
            chain_id,
            ..
        }) => (verdict, mandate, owner, chain_id),
        // 판매자 빈도·서명 불일치 등은 판정만 보여 준다.
        Err(_) => {
            let verdict = crate::agents::verdict(&req);
            let owner = crate::wallet::identity::current_root_owner()?;
            (verdict, None, owner, crate::chain::active_chain().chain_id)
        }
    };
    let o = agent_spend::snapshot(&owner, chain_id).unwrap_or_default();
    // 설정을 확인하지 못하면 빈 세션 표지로 넘겨 프로젝트를 닫힌 것으로 보인다.
    let (idle, session) = match project::idle_secs() {
        Ok(idle) => (idle, project::session_tag()),
        Err(_) => (0, String::new()),
    };
    let decimals = crate::chain::active_chain().usdc_decimals;
    Ok(request_view(
        &req,
        &verdict,
        mandate.as_ref(),
        &o,
        (Clock::now(), idle, &session, decimals),
    ))
}

/// 위임장이 있는 에이전트별 사용액(공식 6종 순서 + 봉인 등록부의 사용자 지정 에이전트 사전순).
/// 봉인과 `mandates.json`을 호출당 1회만 읽어 폴링 비용을 일정하게 유지한다.
#[tauri::command]
pub(crate) async fn get_agent_usage() -> Result<Vec<AgentUsage>, String> {
    agent_usages()
}

/// `get_agent_usage`의 동기 본체(워커 상태 화면이 함께 쓴다).
pub(crate) fn agent_usages() -> Result<Vec<AgentUsage>, String> {
    let owner = crate::wallet::identity::current_root_owner()?;
    let chain = crate::chain::active_chain();
    let o = agent_spend::snapshot(&owner, chain.chain_id)?;
    let Ok(sealed) = crate::seal::gate::sealed_agents() else {
        return Ok(Vec::new());
    };
    if sealed.owner != owner {
        return Ok(Vec::new());
    }
    let store = crate::agents::MandateStore::load(chain.chain_id);
    let clock = Clock::now();
    let mut ids: Vec<String> = crate::policy::AGENT_IDS
        .iter()
        .map(|&s| s.to_string())
        .collect();
    for id in sealed.agents.keys() {
        if !crate::policy::is_official_agent_id(id) {
            ids.push(id.clone());
        }
    }
    let mut out = Vec::new();
    for agent in ids {
        let Some(entry) = sealed.agents.get(&agent) else {
            continue;
        };
        // 한 AI의 위임장을 확인하지 못해도 다른 AI의 사용액은 보여 준다.
        let Ok(Some(m)) = store.active_for(entry, &agent, chain.chain_id, &owner) else {
            continue;
        };
        let usage = o.mandates.get(&m.stem);
        let (used, used_today) =
            usage.map_or(Ok((U256::ZERO, U256::ZERO)), |u| u.used(clock.today))?;
        let unresolved = usage.map_or(Ok(U256::ZERO), |u| u.unresolved(clock.now))?;
        out.push(AgentUsage {
            agent,
            mandate_id: m.id,
            used: usdc_text(used, chain.usdc_decimals),
            used_today: usdc_text(used_today, chain.usdc_decimals),
            unresolved: usdc_text(unresolved, chain.usdc_decimals),
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
