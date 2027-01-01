// 미리보기에서는 공개 계정 정보만 읽는다. RPC 대기 전후에 요청과 활성 대상을 대조한다.
use super::{
    authorization::simulate_x402_preview,
    erc20::simulate_erc20_transfer,
    transfer::{simulate_eth_transfer, simulate_usdc_transfer},
    SimError, SimulationPreview,
};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::FINANCE_GATE;
use crate::history::corpus::GuardScope;
use crate::ipc::{self, PaymentRequest};
use crate::policy::{KIND_TRANSFER, KIND_X402};
use crate::seal::gate::checked_settings;
use crate::store::now_secs;
use crate::tokens::registered;
use crate::transfer::prepare::{parse_fee_wei, Asset, Intent};
use crate::wallet::active_account;
use alloy::primitives::Address;
use std::time::Instant;

const CHANGED: &str = "REVIEW_CHANGED";

fn payment(id: &str, expected: Option<&str>) -> Result<(PaymentRequest, String), String> {
    let req = ipc::visible_request().ok_or(CHANGED)?;
    let hash = crate::ipc::review::request_digest(&req);
    if req.id != id
        || expected.is_some_and(|d| d != hash)
        || now_secs().saturating_sub(req.created) >= 300
    {
        return Err(CHANGED.into());
    }
    ipc::ensure_request_chain(&req)?;
    ipc::ensure_request_account(&req)?;
    Ok((req, hash))
}

pub(super) async fn simulate(
    rpc: &str,
    from: Address,
    chain: ChainConfig,
    kind: &str,
    token: &str,
    to: &str,
    amount: &str,
) -> Result<SimulationPreview, SimError> {
    let intent = Intent::parse(chain, from, token, to, amount)?;
    let Intent {
        from,
        to,
        amount,
        asset,
    } = intent;
    match (kind, asset) {
        (KIND_X402, Asset::Usdc) => simulate_x402_preview(rpc, chain, from, to, amount).await,
        (KIND_TRANSFER, Asset::Eth) => {
            simulate_eth_transfer(rpc, chain, from, to, amount, None).await
        }
        (KIND_TRANSFER, Asset::Usdc) => {
            simulate_usdc_transfer(rpc, chain, from, to, amount, None).await
        }
        _ => Err(SimError::failed("INVALID_PAYMENT")),
    }
}

#[derive(PartialEq, Eq)]
struct Target {
    chain_id: u64,
    account: u32,
    from: Address,
    rpc: String,
    epoch: u64,
    policy_epoch: u64,
}

impl Target {
    fn read(chain_id: u64, account: u32) -> Result<Self, String> {
        let epoch = FINANCE_GATE.wallet_epoch();
        let policy_epoch = FINANCE_GATE.policy_epoch();
        let settings = checked_settings()?;
        let active = active_account()?;
        if settings.chain_id != chain_id
            || active.index != account
            || active_chain().chain_id != chain_id
        {
            return Err(CHANGED.into());
        }
        let from = active.address.parse().map_err(|_| CHANGED)?;
        Ok(Self {
            chain_id,
            account,
            from,
            rpc: crate::policy::pick_rpc(
                settings.rpc_url.trim(),
                false,
                crate::chain::chain_by_id(chain_id)
                    .ok_or(CHANGED)?
                    .default_rpc,
            ),
            epoch,
            policy_epoch,
        })
    }

    fn verify_unchanged(&self, preview: SimulationPreview) -> Result<SimulationPreview, String> {
        if *self != Self::read(self.chain_id, self.account)? {
            return Err(CHANGED.into());
        }
        Ok(preview)
    }
}

fn current_address_check(
    to: &str,
    target: &Target,
) -> Result<crate::similar::SimilarCheck, String> {
    let scope = GuardScope::active()?;
    if scope.chain_id != target.chain_id
        || scope.account != target.account
        || scope.sender.as_bytes20() != target.from.into_array()
    {
        return Err(CHANGED.into());
    }
    crate::similar::check_for_scope(to, &scope)
}

#[tauri::command]
pub(crate) async fn preview_payment(
    id: String,
    request_digest: Option<String>,
) -> Result<SimulationPreview, String> {
    let (req, hash) = payment(&id, request_digest.as_deref())?;
    let chain = active_chain();
    let target = Target::read(chain.chain_id, ipc::request_account_index(&req))?;
    if (req.chain_id != 0 && req.chain_id != target.chain_id)
        || (!req.from.is_empty() && req.from.parse::<Address>().ok() != Some(target.from))
    {
        return Err(CHANGED.into());
    }
    let result = simulate(
        &target.rpc,
        target.from,
        chain,
        &req.kind,
        &req.token,
        &req.to,
        &req.amount,
    )
    .await
    .unwrap_or_else(|e| SimulationPreview::blocked(e, req.kind == KIND_X402));
    payment(&id, Some(&hash))?;
    let mut preview = target.verify_unchanged(result)?;
    if preview.status == super::SimulationStatus::Ok {
        let fee_ceiling_wei = parse_fee_wei(preview.fee_ceiling_wei.as_deref())?;
        preview.review_id = Some(ipc::review::issue_payment_token(
            ipc::review::PaymentToken {
                request_digest: hash,
                chain_id: target.chain_id,
                account: target.account,
                fee_ceiling_wei,
                policy_epoch: target.policy_epoch,
                wallet_epoch: target.epoch,
                issued_at: Instant::now(),
            },
        ));
    } else {
        preview.review_id = None;
    }
    Ok(preview)
}

#[tauri::command]
pub(crate) async fn preview_send(
    token: String,
    token_address: Option<String>,
    to: String,
    amount: String,
    chain_id: u64,
    account: u32,
    address_review_id: Option<String>,
) -> Result<SimulationPreview, String> {
    let chain = active_chain();
    if chain.chain_id != chain_id {
        return Err(CHANGED.into());
    }
    let target = Target::read(chain_id, account)?;
    if let Some(expected) = address_review_id.as_deref() {
        let check = current_address_check(&to, &target).map_err(|_| CHANGED.to_string())?;
        if check.review_id != expected {
            return Err(CHANGED.into());
        }
    }
    let (rpc, from) = (target.rpc.as_str(), target.from);
    let (result, token) = match token_address {
        None => (
            simulate(rpc, from, chain, KIND_TRANSFER, &token, &to, &amount).await,
            token,
        ),
        Some(address) => match registered(chain, &address) {
            Err(e) => (Err(e), token),
            Ok(found) if found.symbol != token => return Err(CHANGED.into()),
            Ok(found) => {
                let result = simulate_erc20_transfer(rpc, chain, from, &found, &to, &amount).await;
                if registered(chain, &address).ok().as_ref() != Some(&found) {
                    return Err(CHANGED.into());
                }
                (result, found.review_key())
            }
        },
    };
    let result = result.unwrap_or_else(|e| SimulationPreview::blocked(e, false));
    let mut preview = target.verify_unchanged(result)?;
    if preview.status == super::SimulationStatus::Ok {
        let check = current_address_check(&to, &target)?;
        if address_review_id
            .as_deref()
            .is_some_and(|expected| check.review_id != expected)
        {
            return Err(CHANGED.into());
        }
        if target != Target::read(target.chain_id, target.account)? {
            return Err(CHANGED.into());
        }
        let fee_ceiling_wei = parse_fee_wei(preview.fee_ceiling_wei.as_deref())?;
        preview.review_id = Some(ipc::review::issue_send_token(ipc::review::SendToken {
            chain_id,
            account,
            token,
            normalized_to: crate::policy::normalize_evm_address(&to)?,
            amount: amount.trim().to_string(),
            address_review_id: check.review_id,
            fee_ceiling_wei,
            policy_epoch: target.policy_epoch,
            wallet_epoch: target.epoch,
            issued_at: Instant::now(),
        }));
    } else {
        if let Some(expected) = address_review_id.as_deref() {
            let check = current_address_check(&to, &target).map_err(|_| CHANGED.to_string())?;
            if check.review_id != expected {
                return Err(CHANGED.into());
            }
        }
        preview.review_id = None;
    }
    Ok(preview)
}
