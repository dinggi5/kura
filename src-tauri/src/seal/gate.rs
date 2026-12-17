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

type ChangeHook = Box<dyn Fn(bool) + Send + Sync>;
static HOOK: OnceLock<ChangeHook> = OnceLock::new();

/// 앱 초기화에서 격리 상태와 seal-changed 이벤트를 연결한다. 콜백은 파일 잠금에 재진입하지 않는다.
#[allow(dead_code)]
pub(crate) fn on_change(hook: impl Fn(bool) + Send + Sync + 'static) -> Result<(), String> {
    HOOK.set(Box::new(hook)).map_err(|_| invalid())
}

pub(super) fn notify(blocked: bool) {
    if blocked {
        crate::session::clear();
    }
    if let Some(hook) = HOOK.get() {
        hook(blocked);
    }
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
    pub rpc_url: String,
    pub auto_lock_secs: u64,
    pub auto_trusted_only: bool,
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
            storage::authenticate(record, keys.fingerprint, false)?;
            Self::from_view(view, keys.account, keys.payment.address().into_array())
        })();
        if result.is_err() {
            storage::block(&keys.owner, id, SealState::Invalid);
        }
        result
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
            rpc_url: pick_rpc(s.rpc_url.trim(), false, chain.default_rpc),
            auto_lock_secs: s
                .auto_lock_mins
                .trim()
                .parse::<u64>()
                .map_err(|_| invalid())?
                .saturating_mul(60),
            auto_trusted_only: s.auto_trusted_only,
            fingerprint: view.wallet.fingerprint(),
            payment_address,
        })
    }

    /// 한도 예약·제출·서명 공개 직전에 같은 정책을 확인한다.
    #[allow(dead_code)]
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
