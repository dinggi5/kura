use super::{
    diff::{Review, SealState},
    invalid,
    model::json_hash,
    storage,
};
use crate::{
    chain::chain_by_id,
    policy::{pick_rpc, WalletOwner},
    settings::ChainLimits,
    wallet::protection::VerifiedSigners,
};
use std::sync::OnceLock;

pub(crate) enum Change {
    Quarantine,
    Resealed,
    Authenticated,
}

type ChangeHook = Box<dyn Fn(Change) + Send + Sync>;
static HOOK: OnceLock<ChangeHook> = OnceLock::new();

/// 앱 초기화에서 격리 상태와 seal-changed 이벤트를 연결한다. 콜백은 파일 잠금에 재진입하지 않는다.
pub(crate) fn on_change(hook: impl Fn(Change) + Send + Sync + 'static) -> Result<(), String> {
    HOOK.set(Box::new(hook)).map_err(|_| invalid())
}

pub(crate) const BLOCKED: &str = "SEAL_BLOCKED";

pub(crate) fn apply_change(change: Change) {
    let blocked = match change {
        Change::Quarantine => true,
        Change::Resealed => false,
        // 첫 비밀번호 검증은 정책 자체를 바꾸지 않는다.
        Change::Authenticated => return,
    };
    crate::finance::FINANCE_GATE.set_seal_blocked(blocked);
    crate::rpc_pool::invalidate_all();
    if blocked {
        crate::session::clear();
        crate::worker::stop_for_seal();
    } else {
        crate::worker::reconcile();
    }
}

pub(super) fn notify(blocked: bool) {
    dispatch(if blocked {
        Change::Quarantine
    } else {
        Change::Resealed
    });
}

fn dispatch(change: Change) {
    if let Some(hook) = HOOK.get() {
        hook(change);
    } else {
        apply_change(change);
    }
}

// 잠긴 지갑도 공개 서명과 디스크가 일치해야 비밀번호를 받을 수 있다.
pub(crate) fn managed_guard() -> Result<storage::SealWriteGuard, String> {
    let guard = storage::guard();
    if crate::settings::wallet_exists() {
        read_checked(false)?;
    }
    Ok(guard)
}

pub(crate) fn checked_settings() -> Result<crate::settings::Settings, String> {
    let _guard = storage::guard();
    read_checked(false)
}

fn unverified_active_auto_limits() -> Option<(bool, bool)> {
    let _guard = storage::guard();
    if crate::finance::FINANCE_GATE.seal_blocked() {
        return None;
    }
    let view = Review::read().ok()?;
    if view.check.state != SealState::Unverified {
        return None;
    }
    let record = view.record?;
    let settings = record.snapshot.settings;
    let limits = settings.limits_by_chain.get(settings.chain_id).ok()?;
    Some((
        limits.auto_approve_usdc != "0",
        limits.auto_daily_usdc.is_some(),
    ))
}

#[cfg(test)]
pub(crate) fn verification_required() -> bool {
    matches!(unverified_active_auto_limits(), Some((true, true)))
}

/// 미확인 봉인의 활성 체인에 대한 `(지갑 확인 필요, 자율 하루 한도 설정 필요)` 안내 상태.
pub(crate) fn unverified_autopay_notice() -> (bool, bool) {
    match unverified_active_auto_limits() {
        Some((true, true)) => (true, false),
        Some((true, false)) => (false, true),
        _ => (false, false),
    }
}

/// 서명과 디스크가 일치하는 봉인의 등록부. 검증하지 못하면 등록 에이전트로 인정하지 않는다.
pub(crate) struct SealedAgents {
    pub owner: WalletOwner,
    pub chain_id: u64,
    pub agents: super::Registry,
}

pub(crate) fn sealed_agents() -> Result<SealedAgents, String> {
    let _guard = storage::guard();
    let view = Review::read().map_err(|_| BLOCKED)?;
    if !matches!(view.check.state, SealState::Ok | SealState::Unverified)
        || crate::finance::FINANCE_GATE.seal_blocked()
    {
        return Err(BLOCKED.into());
    }
    let record = view.record.ok_or(BLOCKED)?;
    let current = view.current.ok_or(BLOCKED)?;
    if current.snapshot != record.snapshot {
        return Err(BLOCKED.into());
    }
    Ok(SealedAgents {
        owner: view.owner,
        chain_id: record.snapshot.settings.chain_id,
        agents: record.snapshot.agents.unwrap_or_default(),
    })
}

pub(crate) fn session_settings() -> Result<crate::settings::Settings, String> {
    let _guard = storage::guard();
    read_checked(true)
}

fn read_checked(require_authenticated: bool) -> Result<crate::settings::Settings, String> {
    let view = Review::read().map_err(|_| BLOCKED)?;
    if (require_authenticated && view.check.state != SealState::Ok)
        || !matches!(view.check.state, SealState::Ok | SealState::Unverified)
        || crate::finance::FINANCE_GATE.seal_blocked()
    {
        return Err(BLOCKED.into());
    }
    Ok(view.current.ok_or(BLOCKED)?.settings)
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct VerifiedPolicy {
    pub owner: WalletOwner,
    pub wallet_id: [u8; 16],
    pub seq: u64,
    pub digest: [u8; 32],
    pub chain_id: u64,
    pub account: u32,
    pub limits: ChainLimits,
    pub trusted: Vec<String>,
    /// 현재 체인의 x402 허용 판매자 쌍(정렬됨).
    pub trusted_sellers: Vec<crate::policy::TrustedSeller>,
    pub rpc_url: String,
    pub auto_lock_secs: u64,
    pub auto_trusted_only: bool,
    pub notify_auto: bool,
    pub notify_hide_amount: bool,
    fingerprint: [u8; 32],
    payment_address: [u8; 20],
}

impl VerifiedPolicy {
    pub(crate) fn verify(keys: &VerifiedSigners) -> Result<Self, String> {
        let _guard = storage::guard();
        let id = keys.protection.id()?;
        let result = (|| {
            let view = Review::read()?;
            if keys.owner != view.owner
                || keys.fingerprint != view.wallet.fingerprint()
                || keys.seal.address().as_slice() != keys.owner.as_bytes20()
                || view.wallet.protection()?.id()? != id
            {
                return Err(invalid());
            }
            let record = view.record.as_ref().ok_or_else(invalid)?;
            if !matches!(view.check.state, SealState::Ok | SealState::Unverified) {
                return Err(invalid());
            }
            let first = view.check.state == SealState::Unverified;
            storage::authenticate(record, keys.fingerprint, false, &keys.seal)?;
            let policy = Self::from_view(view, keys.account, keys.payment.address().into_array())?;
            if first {
                dispatch(Change::Authenticated);
            }
            Ok(policy)
        })();
        if result.is_err() {
            storage::block(&keys.owner, id, SealState::Invalid);
        }
        result
    }

    pub(crate) fn block_after_write_failure(&self) {
        let _guard = storage::guard();
        if !crate::finance::FINANCE_GATE.seal_blocked() {
            storage::block(&self.owner, self.wallet_id, SealState::WriteFailed);
        }
    }

    pub(crate) fn for_payment(keys: &VerifiedSigners) -> Result<Self, String> {
        let policy = Self::verify(keys).map_err(|_| BLOCKED)?;
        if policy.chain_id != crate::chain::active_chain().chain_id
            || policy.account != crate::wallet::active_account_index()
            || crate::finance::FINANCE_GATE.seal_blocked()
        {
            return Err(BLOCKED.into());
        }
        Ok(policy)
    }

    pub(crate) fn validate_payment(
        &self,
        permit: &crate::finance::FinancePermit<'_>,
        req: Option<&crate::ipc::PaymentRequest>,
    ) -> Result<(), String> {
        self.revalidate().map_err(|_| BLOCKED)?;
        if let Some(req) = req {
            crate::ipc::ensure_current(req)?;
        }
        if crate::lock::is_locked() {
            return Err(crate::finance::GateError::EmergencyLocked.user_message());
        }
        crate::finance::FINANCE_GATE
            .validate_before_commit(
                permit,
                permit.op() == crate::finance::FinanceOp::AutoApproval,
            )
            .map_err(|e| e.user_message())
    }

    fn from_view(view: Review, account: u32, payment_address: [u8; 20]) -> Result<Self, String> {
        let record = view.record.ok_or_else(invalid)?;
        let current = view.current.ok_or_else(invalid)?;
        let s = &current.settings;
        let chain = chain_by_id(s.chain_id).ok_or_else(invalid)?;
        if !view
            .wallet
            .matches_accounts(&view.owner, account, payment_address)
            || !s.wallet_owner_matches(&view.owner)
            || current.snapshot != record.snapshot
        {
            return Err(invalid());
        }
        Ok(Self {
            owner: view.owner,
            wallet_id: record.wallet_id.0,
            seq: record.seq,
            digest: json_hash(&record).0,
            chain_id: s.chain_id,
            account,
            limits: record
                .snapshot
                .settings
                .limits_by_chain
                .get(s.chain_id)?
                .display()?,
            trusted: record.snapshot.trusted.get(s.chain_id)?.clone(),
            trusted_sellers: match &record.snapshot.trusted_sellers {
                Some(list) => list.get(s.chain_id)?.clone(),
                None => Vec::new(),
            },
            rpc_url: pick_rpc(s.rpc_url.trim(), false, chain.default_rpc),
            auto_lock_secs: s
                .auto_lock_mins
                .trim()
                .parse::<u64>()
                .map_err(|_| invalid())?
                .saturating_mul(60),
            auto_trusted_only: s.auto_trusted_only,
            notify_auto: s.notify_auto,
            notify_hide_amount: s.notify_hide_amount,
            fingerprint: view.wallet.fingerprint(),
            payment_address,
        })
    }

    /// 한도 예약·제출·서명 공개 직전에 같은 정책을 확인한다.
    pub(crate) fn revalidate(&self) -> Result<(), String> {
        let _guard = storage::guard();
        let current = Review::read().and_then(|view| {
            if view.check.state != SealState::Ok {
                return Err(invalid());
            }
            Self::from_view(view, self.account, self.payment_address)
        });
        match current {
            Ok(policy) if policy == *self => Ok(()),
            // 이미 검증된 새 정책은 유지하고, 이전 정책으로 시작한 작업만 중단한다.
            Ok(_) => Err(super::STALE.into()),
            Err(e) => {
                storage::block(&self.owner, self.wallet_id, SealState::Invalid);
                Err(e)
            }
        }
    }
}
