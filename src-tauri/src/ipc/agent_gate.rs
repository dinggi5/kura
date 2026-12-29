// 에이전트 판정·위임장(AI 예산)·판매자 빈도 검사와 승인 직전 사용액 예약.
// 위임장 밖·서명 불일치·판매자 빈도 초과는 창 없이 거절하고, 승인 직전에 같은 검사를 다시 한 뒤 장부에 예약한다.

use super::{PaymentRequest, PaymentResult};
use crate::agent_spend::{self, Clock, OwnerAgentSpend};
use crate::agents::{ActiveMandate, Verdict};
use crate::history::AgentTag;
use crate::i18n::{tf, ts};
use crate::policy::{WalletOwner, KIND_X402};
use crate::project::{self, Facts};
use alloy::primitives::U256;

/// 요청 한 건의 에이전트 판정 묶음.
#[derive(Clone, Debug)]
pub(crate) struct AgentContext {
    pub(crate) verdict: Verdict,
    pub(crate) mandate: Option<ActiveMandate>,
    pub(crate) owner: WalletOwner,
    pub(crate) chain_id: u64,
    /// x402는 리소스의 정규화 origin, 송금은 소문자 받는 주소.
    pub(crate) seller: String,
    /// USDC 결제의 최소 단위 금액(USDC가 아니면 None).
    pub(crate) amount: Option<U256>,
    pub(crate) taint_clean: bool,
}

/// 창 없이 돌려보낼 거절(`Refuse`)과 판정 자체를 못 한 실패(`Fail`)를 나눈다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GateError {
    Refuse { reason: String, verdict: Verdict },
    Fail(String),
}

impl GateError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::Refuse { reason, .. } | Self::Fail(reason) => reason,
        }
    }
}

/// 예약 단계 거절 사유(위임장 범위 밖 차단인지 구분해 차단 집계 정확도를 유지한다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReserveError {
    pub(crate) message: String,
    pub(crate) outside_mandate: bool,
}

pub(crate) use super::budget::{mandate_outside, outside_message, Outside};

pub(crate) fn seller_of(req: &PaymentRequest) -> String {
    if req.kind == KIND_X402 {
        crate::history::guard::normalize_resource_url(&req.resource)
            .map(|(origin, _)| origin)
            .unwrap_or_default()
    } else {
        crate::policy::normalize_evm_address(&req.to).unwrap_or_default()
    }
}

fn bad_sig_message() -> String {
    ts!(
        "AI 서명이 맞지 않아 결제 요청을 받지 않았습니다 — 아무것도 결제하지 않았습니다. 지갑 앱에서 AI 연결을 다시 확인해 주십시오.",
        "The AI's signature didn't match, so the request was refused and nothing was paid. Check the AI connection in the wallet app."
    )
    .into()
}

fn rate_message(origin: &str) -> String {
    let host = crate::policy::sanitize_display_label(crate::policy::origin_host(origin), 80);
    let n = crate::policy::SELLER_PER_MIN;
    tf!(
        "같은 판매자({host})에 1분 동안 결제가 {n}건을 넘어 막았습니다 — 아무것도 결제하지 않았습니다. 잠시 뒤 다시 시도하십시오.",
        "Blocked: more than {n} payments to the same seller ({host}) within a minute — nothing was paid. Try again shortly."
    )
}

/// 활성 계정 내역으로 판매자 빈도를 본다(MCP 사전 차단과 같은 기준).
fn seller_rate_exceeded(req: &PaymentRequest, origin: &str) -> bool {
    if req.kind != KIND_X402 || origin.is_empty() {
        return false;
    }
    let Ok(active) = crate::wallet::active_account() else {
        return false;
    };
    let list: Vec<_> = crate::history::read_account_history(active.index)
        .into_iter()
        .filter(|e| crate::policy::history_owned_by(e, &active.address))
        .collect();
    crate::policy::seller_rate_exceeded(&list, origin, crate::store::now_secs())
}

/// 요청을 판정한다. 서명 불일치·판매자 빈도 초과는 `Refuse`.
pub(crate) fn context(req: &PaymentRequest) -> Result<AgentContext, GateError> {
    let verdict = crate::agents::verdict(req);
    if verdict == Verdict::BadSig {
        return Err(GateError::Refuse {
            reason: bad_sig_message(),
            verdict,
        });
    }
    let seller = seller_of(req);
    if seller_rate_exceeded(req, &seller) {
        return Err(GateError::Refuse {
            reason: rate_message(&seller),
            verdict,
        });
    }
    let owner = crate::wallet::identity::current_root_owner().map_err(GateError::Fail)?;
    let chain = crate::chain::active_chain();
    let mandate = match &verdict {
        Verdict::Registered { id, .. } => {
            crate::agents::mandate_for(id, chain.chain_id, &owner).map_err(GateError::Fail)?
        }
        _ => None,
    };
    let amount = if req.token == "USDC" {
        let v = crate::limits::parse_usdc_nonneg(&req.amount, chain.usdc_decimals)
            .map_err(GateError::Fail)?;
        Some(v)
    } else {
        None
    };
    Ok(AgentContext {
        verdict,
        mandate,
        owner,
        chain_id: chain.chain_id,
        seller,
        amount,
        taint_clean: project::taint_clean(&req.taint),
    })
}

impl AgentContext {
    pub(crate) fn facts<'a>(&'a self, req: &'a PaymentRequest) -> Option<Facts<'a>> {
        let Verdict::Registered { id, address } = &self.verdict else {
            return None;
        };
        Some(Facts {
            agent: id,
            agent_address: address,
            project: &req.project,
            kind: &req.kind,
            token: &req.token,
            chain_id: self.chain_id,
            from: &req.from,
            seller: &self.seller,
            taint_clean: self.taint_clean,
            amount: self.amount.unwrap_or(U256::ZERO),
        })
    }

    /// 사용액 장부 사본으로 위임장 밖인지 본다(없으면 None).
    pub(crate) fn outside(
        &self,
        o: &OwnerAgentSpend,
        now: u64,
        today: u64,
    ) -> Result<Option<Outside>, String> {
        let Some(m) = &self.mandate else {
            return Ok(None);
        };
        let used = o
            .mandates
            .get(&m.stem)
            .map_or(Ok((U256::ZERO, U256::ZERO)), |u| u.used(today))?;
        mandate_outside(&m.body, m.stale, &self.seller, self.amount, used, now)
    }

    /// 서명 기록에 남길 표지(등록 에이전트만). 예약까지 통과한 위임장은 이 결제를 덮는다.
    pub(crate) fn tag(&self, req: &PaymentRequest) -> Option<AgentTag> {
        let Verdict::Registered { id, .. } = &self.verdict else {
            return None;
        };
        Some(AgentTag {
            agent: id.clone(),
            project: if crate::policy::project_ok(&req.project) {
                req.project.clone()
            } else {
                String::new()
            },
            mandate: self
                .mandate
                .as_ref()
                .map(|m| m.id.clone())
                .unwrap_or_default(),
        })
    }
}

/// 승인 경로.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// 사람의 비밀번호 승인. `Some`이면 «프로젝트 전체» 예산(최소 단위).
    Human(Option<U256>),
    /// 전역 자율 한도 승인. `auto_daily`는 자율 하루 한도(최소 단위)다.
    Auto { auto_daily: U256 },
    /// 열린 프로젝트 예산 승인.
    Project,
}

/// 승인 창의 «프로젝트 전체» 예산 문자열을 읽고, 열 수 있는 결제인지 서명 전에 본다.
pub(crate) fn human_mode(
    req: &PaymentRequest,
    ctx: &AgentContext,
    budget: Option<&str>,
) -> Result<Mode, String> {
    let Some(raw) = budget.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Mode::Human(None));
    };
    let decimals = crate::chain::active_chain().usdc_decimals;
    let budget = crate::limits::parse_usdc_nonneg(raw, decimals)?;
    project::open_check(ctx.facts(req).as_ref(), budget)?;
    Ok(Mode::Human(Some(budget)))
}

/// 장부에 잡아 둔 예약. 결말은 `settle`로 적는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hold {
    pub(crate) owner: WalletOwner,
    pub(crate) chain_id: u64,
    pub(crate) request_id: String,
    /// 위임장이 이 결제를 덮었는지.
    pub(crate) mandate: bool,
}

/// 예약 판정 환경(시각·자동 잠금 시간·세션 표지·USDC 자릿수).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Env<'a> {
    pub(crate) clock: Clock,
    pub(crate) idle: u64,
    pub(crate) session: &'a str,
    pub(crate) decimals: u8,
}

fn not_registered(budget: U256) -> String {
    project::open_check(None, budget).err().unwrap_or_default()
}

/// 장부 사본 위에서 검사와 예약을 한다(순수, 잠금 안에서 호출).
#[cfg(test)]
pub(crate) fn apply_plan(
    o: &mut OwnerAgentSpend,
    req: &PaymentRequest,
    ctx: &AgentContext,
    mode: Mode,
    env: Env,
) -> Result<bool, String> {
    let mut ignored = false;
    apply_plan_flagged(o, req, ctx, mode, env, &mut ignored)
}

fn apply_plan_flagged(
    o: &mut OwnerAgentSpend,
    req: &PaymentRequest,
    ctx: &AgentContext,
    mode: Mode,
    env: Env,
    outside_mandate: &mut bool,
) -> Result<bool, String> {
    let Env {
        clock,
        idle,
        session,
        decimals,
    } = env;
    project::close_stale(o, clock.now, idle, session);
    if let Some(out) = ctx.outside(o, clock.now, clock.today)? {
        *outside_mandate = true;
        return Err(outside_message(&out, decimals));
    }
    let facts = ctx.facts(req);
    let mut charged = false;
    match (mode, facts.as_ref()) {
        (Mode::Human(Some(budget)), f) => {
            let f = f.ok_or_else(|| not_registered(budget))?;
            project::open_or_raise(o, f, budget, &req.id, clock, session)?;
            charged = true;
        }
        (Mode::Project, Some(f)) => {
            if !project::charge_auto(o, f, &req.id, clock, idle, session)? {
                return Err(crate::session::NEEDS_PASSWORD.into());
            }
            charged = true;
        }
        (Mode::Project, None) => return Err(crate::session::NEEDS_PASSWORD.into()),
        (Mode::Human(None), Some(f)) if crate::policy::project_ok(f.project) => {
            charged |= project::join_open(o, f, &req.id, clock)?;
        }
        (Mode::Auto { .. }, Some(f))
            if crate::policy::project_ok(f.project) && project::has_open(o, f) =>
        {
            // 열린 프로젝트 예산이 있는 요청은 전역 자율 결제로 우회하지 않는다.
            return Err(crate::session::NEEDS_PASSWORD.into());
        }
        _ => {}
    }
    if let (Some(m), Some(amount)) = (&ctx.mandate, ctx.amount) {
        o.mandates.entry(m.stem.clone()).or_default().reserve(
            &req.id,
            amount,
            clock.today,
            clock.now,
        )?;
        charged = true;
    }
    Ok(charged)
}

/// 승인 직전에 다시 검사하고 장부에 예약한다. 장부가 필요 없는 요청은 `None`.
pub(crate) async fn reserve(
    req: &PaymentRequest,
    ctx: &AgentContext,
    mode: Mode,
) -> Result<Option<Hold>, ReserveError> {
    let registered = matches!(ctx.verdict, Verdict::Registered { .. });
    if ctx.mandate.is_none() && !registered && mode != Mode::Project {
        if let Mode::Human(Some(budget)) = mode {
            return Err(ReserveError {
                message: not_registered(budget),
                outside_mandate: false,
            });
        }
        return Ok(None);
    }
    let idle = project::idle_secs().map_err(|message| ReserveError {
        message,
        outside_mandate: false,
    })?;
    let session = project::session_tag();
    let decimals = crate::chain::active_chain().usdc_decimals;
    let mut outside_mandate = false;
    let charged = agent_spend::update(&ctx.owner, ctx.chain_id, |o, clock| {
        let env = Env {
            clock,
            idle,
            session: &session,
            decimals,
        };
        apply_plan_flagged(o, req, ctx, mode, env, &mut outside_mandate)
    })
    .await
    .map_err(|message| ReserveError {
        message,
        outside_mandate,
    })?;
    Ok(charged.then(|| Hold {
        owner: ctx.owner.clone(),
        chain_id: ctx.chain_id,
        request_id: req.id.clone(),
        mandate: ctx.mandate.is_some(),
    }))
}

/// 실행 결과의 링크(x402 nonce 또는 거래 해시). 서명·제출이 없었으면 None.
pub(crate) fn link_of(outcome: &Result<PaymentResult, String>) -> Option<String> {
    outcome.as_ref().ok().map(|r| {
        r.x402
            .as_ref()
            .map_or_else(|| r.tx_hash.clone(), |p| p.authorization.nonce.clone())
    })
}

/// 승인 결말로 예약을 확정하거나(링크가 있으면) 1회 환불한다.
pub(crate) async fn settle(hold: Option<Hold>, link: Option<String>) {
    let Some(hold) = hold else { return };
    agent_spend::settle(
        &hold.owner,
        hold.chain_id,
        &hold.request_id,
        link.as_deref(),
    )
    .await;
}

#[cfg(test)]
#[path = "gate_tests.rs"]
pub(super) mod tests;
