// 수동 송금과 IPC 결제 모두 검증한 정책과 같은 미서명 요청을 사용한다.
use super::{
    broadcast, ensure_seen_target,
    erc20::{do_send_erc20, units_text},
    prepare::{Asset, Intent},
    settle_broadcast, Journal, ManualSendError, SendError,
};
use crate::{
    chain::{active_chain, with_pinned_chain},
    finance::{FinanceOp, FinancePermit, FINANCE_GATE},
    history::{corpus::GuardScope, log_attempt, log_token_attempt},
    ipc::{review, PaymentRequest},
    limits::{parse_limit_eth, parse_limit_usdc, reserve_spend},
    seal::gate::{checked_settings, VerifiedPolicy},
    similar::check_for_scope,
    simulate::SimError,
    tokens::registered,
    wallet::{unlock_verified, with_pinned_account},
};
use alloy::primitives::U256;
use alloy::signers::local::PrivateKeySigner;
use zeroize::Zeroizing;

pub(super) enum SendAsset {
    Builtin(&'static str),
    /// 홈에 등록한 토큰의 계약 주소. 기호와 자릿수는 받지 않고 등록 목록에서 읽는다.
    Registered(String),
}

pub(super) struct ManualSend {
    pub(super) asset: SendAsset,
    pub(super) to: String,
    pub(super) amount: String,
    pub(super) chain_id: u64,
    pub(super) account: u32,
    pub(super) review_id: Option<String>,
    pub(super) address_confirmed: Option<bool>,
    pub(super) max_fee_wei: Option<String>,
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn send_eth(
    password: String,
    to: String,
    amount: String,
    chain_id: u64,
    account: u32,
    review_id: Option<String>,
    address_confirmed: Option<bool>,
    max_fee_wei: Option<String>,
) -> Result<String, ManualSendError> {
    ManualSend {
        asset: SendAsset::Builtin("ETH"),
        to,
        amount,
        chain_id,
        account,
        review_id,
        address_confirmed,
        max_fee_wei,
    }
    .run(Zeroizing::new(password))
    .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn send_usdc(
    password: String,
    to: String,
    amount: String,
    chain_id: u64,
    account: u32,
    review_id: Option<String>,
    address_confirmed: Option<bool>,
    max_fee_wei: Option<String>,
) -> Result<String, ManualSendError> {
    ManualSend {
        asset: SendAsset::Builtin("USDC"),
        to,
        amount,
        chain_id,
        account,
        review_id,
        address_confirmed,
        max_fee_wei,
    }
    .run(Zeroizing::new(password))
    .await
}

impl ManualSend {
    pub(super) async fn run(self, password: Zeroizing<String>) -> Result<String, ManualSendError> {
        let permit = FINANCE_GATE
            .try_enter(FinanceOp::ManualSend)
            .map_err(|e| e.user_message())?;
        let settings = checked_settings()?;
        ensure_seen_target(self.chain_id, self.account)?;
        let scope = GuardScope::active()?;
        if scope.chain_id != self.chain_id
            || scope.account != self.account
            || settings.chain_id != self.chain_id
        {
            return Err("REVIEW_CHANGED".to_string().into());
        }
        let check = check_for_scope(&self.to, &scope)?;
        let (listed, token_key) = match &self.asset {
            SendAsset::Builtin(name) => (None, name.to_string()),
            SendAsset::Registered(address) => {
                let token = registered(active_chain(), address).map_err(SendError::from)?;
                let key = token.review_key();
                (Some(token), key)
            }
        };
        let normalized_to = crate::policy::normalize_evm_address(&self.to)?;
        let max_fee_wei = super::prepare::parse_fee_wei(self.max_fee_wei.as_deref())?;
        let bound_fee = review::verify_send_token(
            self.review_id.as_deref(),
            &review::SendTokenExpect {
                chain_id: self.chain_id,
                account: self.account,
                token: &token_key,
                normalized_to: &normalized_to,
                amount: self.amount.trim(),
                max_fee_wei,
                policy_epoch: FINANCE_GATE.policy_epoch(),
                wallet_epoch: FINANCE_GATE.wallet_epoch(),
            },
            &check,
            self.address_confirmed,
        )?;
        let token_id = self.review_id.clone();
        with_pinned_chain(
            self.chain_id,
            with_pinned_account(self.account, async {
                let (to, amount) = (self.to.trim(), self.amount.trim());
                let keys = unlock_verified(&password).inspect_err(|e| match &listed {
                    Some(token) => log_token_attempt(token, to, amount, "failed", e),
                    None => log_attempt(&token_key, to, amount, "failed", e),
                })?;
                drop(password);
                let policy = VerifiedPolicy::for_payment(&keys)?;
                let sent = match &listed {
                    Some(token) => {
                        let signer = &keys.payment;
                        do_send_erc20(&permit, &policy, signer, token, to, amount, bound_fee).await
                    }
                    None => {
                        do_send(
                            &permit,
                            &policy,
                            &keys.payment,
                            &token_key,
                            to,
                            amount,
                            None,
                            Some(bound_fee),
                            None,
                            None,
                        )
                        .await
                    }
                };
                if matches!(sent, Ok(_) | Err(SendError::Unknown { .. })) {
                    if let Some(id) = token_id.as_deref() {
                        review::consume_preview_token(id);
                    }
                }
                // 신뢰 목록은 승인 창에서 사용자가 고른 경우에만 늘린다.
                Ok(sent?)
            }),
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn do_send(
    permit: &FinancePermit<'_>,
    policy: &VerifiedPolicy,
    signer: &PrivateKeySigner,
    token: &str,
    to: &str,
    amount: &str,
    req: Option<&PaymentRequest>,
    max_fee_wei: Option<U256>,
    tag: Option<&crate::history::AgentTag>,
    auto_daily: Option<U256>,
) -> Result<String, SendError> {
    let chain = active_chain();
    let to = to.trim();
    let amt = amount.trim();
    let intent = Intent::parse(chain, signer.address(), token, to, amt)?;
    let limits = &policy.limits;
    let dec = chain.usdc_decimals;
    let (single, daily, decimals) = match intent.asset {
        Asset::Eth => (
            parse_limit_eth(&limits.single_eth, chain.testnet)?,
            parse_limit_eth(&limits.daily_eth, chain.testnet)?,
            18,
        ),
        Asset::Usdc => (
            parse_limit_usdc(&limits.single_usdc, dec, chain.testnet)?,
            parse_limit_usdc(&limits.daily_usdc, dec, chain.testnet)?,
            dec,
        ),
        Asset::Erc20 { .. } => return Err(SimError::failed("INVALID_PAYMENT").into()),
    };
    policy.validate_payment(permit, req)?;
    let checked = super::prepare::prepare_and_simulate(
        policy,
        chain,
        intent,
        permit.op() == FinanceOp::AutoApproval,
        max_fee_wei,
    )
    .await?;
    policy.validate_payment(permit, req)?;
    let blocked_tag = tag.map(crate::history::AgentTag::without_mandate);
    let reservation = reserve_spend(
        permit,
        &policy.owner,
        token,
        intent.amount,
        single,
        daily,
        decimals,
        auto_daily,
    )
    .await
    .inspect_err(|e| {
        crate::x402::log_blocked_unless_handoff(token, to, amt, e, None, blocked_tag.as_ref())
    })?;
    // `.5`·`1.`처럼 적은 금액도 내역에는 한 가지 표기로 남긴다.
    let journal = Journal::new(
        &signer.address().to_string(),
        token,
        to,
        &units_text(intent.amount, decimals),
        &reservation,
        tag,
    );
    let sent = Box::pin(broadcast(permit, policy, signer, checked, &journal, req)).await;
    settle_broadcast(sent, &journal).await
}
