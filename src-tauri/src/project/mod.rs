// 프로젝트 예산 — 사람이 승인한 한 프로젝트의 x402 결제를 예산 안에서 자동 승인한다.
// 예산은 사람의 비밀번호 승인에서만 열리고, 앱 재시작·세션 잠금·긴급 잠금·자동 잠금 시간 초과면 닫힌다.

mod rules;
#[cfg(test)]
mod tests;

pub(crate) use rules::*;

use crate::agent_spend::{self, decimal, usdc_text, ProjectBudget};
use crate::finance::FINANCE_GATE;
use serde::Serialize;
use std::sync::LazyLock;

/// 앱 실행마다 새로 뽑는 표지. 디스크에 남은 예산이 다음 실행의 세션 번호와 우연히 맞지 않게 한다.
static BOOT: LazyLock<u64> = LazyLock::new(|| {
    use rand::RngCore;
    rand::rngs::OsRng.next_u64()
});

/// 현재 세션 표지. 세션을 지우는 모든 경로(잠금·긴급 잠금·유휴 만료·지갑 변경)가 번호를 올린다.
pub(crate) fn session_tag() -> String {
    format!("{:016x}:{}", *BOOT, FINANCE_GATE.session_epoch())
}

/// 자동 잠금 시간(초). 설정을 확인하지 못하면 0을 돌려주지 않고 Err로 닫는다.
pub(crate) fn idle_secs() -> Result<u64, String> {
    Ok(crate::session::auto_lock_secs(
        &crate::seal::gate::checked_settings()?,
    ))
}

/// 메뉴바·승인 창의 열린 프로젝트 상태(금액은 USDC 십진 문자열).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectView {
    pub(crate) project: String,
    pub(crate) agent: String,
    pub(crate) chain_id: u64,
    /// 예산을 연 계정의 소문자 주소.
    pub(crate) from: String,
    pub(crate) budget: String,
    pub(crate) spent: String,
    pub(crate) sellers: Vec<String>,
    pub(crate) opened_at: u64,
    pub(crate) last_active: u64,
}

pub(crate) fn view(p: &ProjectBudget, decimals: u8) -> Result<ProjectView, String> {
    Ok(ProjectView {
        project: p.project.clone(),
        agent: p.agent.clone(),
        chain_id: p.chain_id,
        from: p.from.to_ascii_lowercase(),
        budget: usdc_text(decimal(&p.budget)?, decimals),
        spent: usdc_text(decimal(&p.spent)?, decimals),
        sellers: p.sellers.clone(),
        opened_at: p.opened_at,
        last_active: p.last_active,
    })
}

/// 활성 계정의 열린 프로젝트(가장 최근에 쓴 것).
pub(crate) fn open_for(
    projects: &std::collections::BTreeMap<String, ProjectBudget>,
    from: &str,
    now: u64,
    idle: u64,
    session: &str,
) -> Option<ProjectBudget> {
    projects
        .values()
        .filter(|p| p.from.eq_ignore_ascii_case(from) && is_open(p, now, idle, session))
        .max_by_key(|p| p.last_active)
        .cloned()
}

#[allow(dead_code)] // 커맨드 등록 전 호출자가 없다.
#[tauri::command]
pub(crate) async fn project_status() -> Option<ProjectView> {
    let owner = crate::wallet::identity::current_root_owner().ok()?;
    let from = crate::wallet::active_account().ok()?.address;
    let chain = crate::chain::active_chain();
    let idle = idle_secs().ok()?;
    let o = agent_spend::snapshot(&owner, chain.chain_id).ok()?;
    let clock = agent_spend::Clock::now();
    let p = open_for(&o.projects, &from, clock.now, idle, &session_tag())?;
    view(&p, chain.usdc_decimals).ok()
}

/// 열린 프로젝트 예산을 모두 닫는다(사용액 기록은 남긴다).
#[allow(dead_code)] // 커맨드 등록 전 호출자가 없다.
#[tauri::command]
pub(crate) async fn end_project() -> Result<(), String> {
    let owner = crate::wallet::identity::current_root_owner()?;
    let chain_id = crate::chain::active_chain().chain_id;
    agent_spend::update(&owner, chain_id, |o, _| {
        for p in o.projects.values_mut() {
            p.closed = true;
        }
        Ok(())
    })
    .await
}
