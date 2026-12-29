// 프로젝트 예산의 열기·늘리기·자동 승인 판정(순수 함수).

use crate::agent_spend::{decimal, Clock, OwnerAgentSpend, ProjectBudget};
use crate::i18n::ts;
use crate::ipc::risk::Risk;
use crate::policy::{TaintEvidence, KIND_X402};
use alloy::primitives::U256;

/// 프로젝트 예산을 판정하는 요청 사실(등록 에이전트 요청에서만 만든다).
#[derive(Clone, Debug)]
pub(crate) struct Facts<'a> {
    pub(crate) agent: &'a str,
    pub(crate) agent_address: &'a str,
    pub(crate) project: &'a str,
    pub(crate) kind: &'a str,
    pub(crate) token: &'a str,
    pub(crate) chain_id: u64,
    pub(crate) from: &'a str,
    /// x402 리소스의 정규화 origin(없으면 빈 문자열).
    pub(crate) seller: &'a str,
    pub(crate) taint_clean: bool,
    pub(crate) amount: U256,
}

/// 에이전트 id와 계정 주소에는 `:`가 없으므로 앞의 두 구분자로 경계가 정해진다.
pub(crate) fn project_key(agent: &str, from: &str, project: &str) -> String {
    format!("{agent}:{}:{project}", from.trim().to_ascii_lowercase())
}

pub(crate) fn taint_clean(t: &TaintEvidence) -> bool {
    t.taint_checked && t.tainted_from.as_deref() == Some("")
}

/// 닫힘 표시가 없고, 연 세션이 그대로이며, 자동 잠금 시간 안에 쓰인 예산만 열려 있다.
pub(crate) fn is_open(p: &ProjectBudget, now: u64, idle: u64, session: &str) -> bool {
    !p.closed
        && !session.is_empty()
        && p.session == session
        && (idle == 0 || now.saturating_sub(p.last_active) < idle)
}

/// 더 이상 열려 있지 않은 예산에 닫힘을 적는다.
pub(crate) fn close_stale(o: &mut OwnerAgentSpend, now: u64, idle: u64, session: &str) {
    for p in o.projects.values_mut() {
        if !p.closed && !is_open(p, now, idle, session) {
            p.closed = true;
        }
    }
}

fn nothing_paid(msg: &str) -> String {
    format!(
        "{msg} {}",
        ts!("아무것도 결제하지 않았습니다.", "Nothing was paid.")
    )
}

/// 승인 창의 «프로젝트 전체» 선택이 이 결제에 쓸 수 있는지 서명 전에 본다.
pub(crate) fn open_check(f: Option<&Facts>, budget: U256) -> Result<(), String> {
    let Some(f) = f else {
        return Err(nothing_paid(ts!(
            "등록된 AI의 결제에만 프로젝트 예산을 열 수 있습니다.",
            "A project budget can only be opened for a registered AI's payment."
        )));
    };
    if !crate::policy::project_ok(f.project) {
        return Err(nothing_paid(ts!(
            "프로젝트 이름이 없는 결제라 프로젝트 예산을 열 수 없습니다.",
            "This payment has no project name, so a project budget can't be opened."
        )));
    }
    if !is_project_payment(f) || f.seller.is_empty() {
        return Err(nothing_paid(ts!(
            "프로젝트 예산은 USDC로 사는 x402 결제에만 열 수 있습니다.",
            "A project budget only covers x402 payments in USDC."
        )));
    }
    if !f.taint_clean {
        return Err(nothing_paid(ts!(
            "다른 곳의 응답에서 이어졌을 수 있는 결제라 프로젝트 예산을 열 수 없습니다. 이 결제만 승인해 주십시오.",
            "This payment may have been prompted by another site's response, so a project budget can't be opened. Approve just this payment."
        )));
    }
    if budget.is_zero() || budget < f.amount {
        return Err(nothing_paid(ts!(
            "프로젝트 예산이 이번 결제 금액보다 작습니다.",
            "The project budget is smaller than this payment."
        )));
    }
    Ok(())
}

fn matches(p: &ProjectBudget, f: &Facts) -> bool {
    p.project == f.project
        && p.agent == f.agent
        && p.agent_address.eq_ignore_ascii_case(f.agent_address)
        && p.chain_id == f.chain_id
        && p.from.eq_ignore_ascii_case(f.from)
}

/// 사람이 고른 예산으로 프로젝트를 열거나(같은 프로젝트면 늘리고 판매자를 더하고) 이번 결제를 예약한다.
/// 한 소유자에게 열린 프로젝트는 하나뿐이라 다른 프로젝트는 닫는다.
pub(crate) fn open_or_raise(
    o: &mut OwnerAgentSpend,
    f: &Facts,
    budget: U256,
    request_id: &str,
    clock: Clock,
    session: &str,
) -> Result<(), String> {
    open_check(Some(f), budget)?;
    let key = project_key(f.agent, f.from, f.project);
    let current = o
        .projects
        .get(&key)
        .filter(|p| !p.closed && matches(p, f))
        .cloned();
    let spent = current
        .as_ref()
        .map_or(Ok(U256::ZERO), |p| decimal(&p.spent))?;
    if spent.saturating_add(f.amount) > budget {
        return Err(nothing_paid(ts!(
            "프로젝트 예산이 이미 쓴 금액과 이번 결제를 합친 것보다 작습니다.",
            "The project budget is smaller than what's already spent plus this payment."
        )));
    }
    for (k, p) in o.projects.iter_mut() {
        if *k != key {
            p.closed = true;
        }
    }
    let mut p = current.unwrap_or_else(|| ProjectBudget {
        project: f.project.into(),
        agent: f.agent.into(),
        agent_address: f.agent_address.to_ascii_lowercase(),
        chain_id: f.chain_id,
        from: f.from.to_ascii_lowercase(),
        budget: "0".into(),
        spent: "0".into(),
        sellers: Vec::new(),
        opened_at: clock.now,
        last_active: clock.now,
        closed: false,
        session: session.into(),
        charges: Default::default(),
    });
    p.budget = budget.to_string();
    p.session = session.into();
    p.last_active = clock.now;
    p.add_seller(f.seller);
    p.reserve(request_id, f.amount, clock.today, clock.now)?;
    o.projects.insert(key, p);
    Ok(())
}

/// 프로젝트 예산이 적용되는 결제 종류(`x402` + `USDC`).
pub(crate) fn is_project_payment(f: &Facts) -> bool {
    f.kind == KIND_X402 && f.token == "USDC"
}

/// 같은 `(agent, from, project)`로 열려 있는 프로젝트 예산이 있는지 본다(`close_stale` 이후 호출).
/// 프로젝트 예산은 `x402 + USDC`만 덮으므로 다른 결제 종류·토큰에는 적용하지 않는다.
pub(crate) fn has_open(o: &OwnerAgentSpend, f: &Facts) -> bool {
    if !is_project_payment(f) {
        return false;
    }
    let key = project_key(f.agent, f.from, f.project);
    o.projects.get(&key).is_some_and(|p| !p.closed)
}

/// 열린 같은 프로젝트에 이번 결제를 더한다(사람이 «이 결제만» 승인한 경우, 판매자는 더하지 않는다).
pub(crate) fn join_open(
    o: &mut OwnerAgentSpend,
    f: &Facts,
    request_id: &str,
    clock: Clock,
) -> Result<bool, String> {
    if !is_project_payment(f) {
        return Ok(false);
    }
    let key = project_key(f.agent, f.from, f.project);
    let Some(p) = o
        .projects
        .get_mut(&key)
        .filter(|p| !p.closed && matches(p, f))
    else {
        return Ok(false);
    };
    p.reserve(request_id, f.amount, clock.today, clock.now)?;
    p.last_active = clock.now;
    Ok(true)
}

/// 자동 승인 조건: 같은 프로젝트·에이전트 주소·체인·계정, 사람이 승인한 판매자, 출처 추적 깨끗, 잔액 이내.
pub(crate) fn auto_covers(p: &ProjectBudget, f: &Facts) -> bool {
    !p.closed
        && matches(p, f)
        && crate::policy::project_ok(f.project)
        && is_project_payment(f)
        && f.taint_clean
        && !f.seller.is_empty()
        && p.sellers
            .binary_search_by(|s| s.as_str().cmp(f.seller))
            .is_ok()
        && !f.amount.is_zero()
        && p.remaining().is_ok_and(|left| f.amount <= left)
}

/// 프로젝트 예산 결제는 같은 판매자 연속 결제(`Rapid`)만 예외로 두고, 다른 위험은 사람에게 넘긴다.
pub(crate) fn risks_allow(risks: &[Risk]) -> bool {
    risks.iter().all(|r| matches!(r, Risk::Rapid { .. }))
}

/// 열린 프로젝트가 이 결제를 덮으면 예약하고 true. 덮지 않으면 아무것도 바꾸지 않는다.
pub(crate) fn charge_auto(
    o: &mut OwnerAgentSpend,
    f: &Facts,
    request_id: &str,
    clock: Clock,
    idle: u64,
    session: &str,
) -> Result<bool, String> {
    let key = project_key(f.agent, f.from, f.project);
    let Some(p) = o.projects.get_mut(&key) else {
        return Ok(false);
    };
    if !is_open(p, clock.now, idle, session) || !auto_covers(p, f) {
        return Ok(false);
    }
    p.reserve(request_id, f.amount, clock.today, clock.now)?;
    p.last_active = clock.now;
    Ok(true)
}
