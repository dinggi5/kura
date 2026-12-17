// 미리보기에서는 공개 계정 정보만 읽는다. RPC 대기 전후에 요청과 활성 대상을 대조한다.
use super::{
    authorization::simulate_x402_preview,
    transfer::{simulate_eth_transfer, simulate_usdc_transfer},
    SimError, SimulationPreview,
};
use crate::chain::{active_chain, ChainConfig};
use crate::finance::FINANCE_GATE;
use crate::ipc::{self, PaymentRequest};
use crate::policy::{KIND_TRANSFER, KIND_X402};
use crate::seal::gate::checked_settings;
use crate::store::now_secs;
use crate::transfer::prepare::{Asset, Intent};
use crate::wallet::active_account;
use alloy::primitives::{keccak256, Address};

const CHANGED: &str = "REVIEW_CHANGED";

fn payment(id: &str, expected: Option<&str>) -> Result<(PaymentRequest, String), String> {
    let req = ipc::live_request().ok_or(CHANGED)?;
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

    fn finish(
        &self,
        mut preview: SimulationPreview,
        input: impl serde::Serialize,
    ) -> Result<SimulationPreview, String> {
        if *self != Self::read(self.chain_id, self.account)? {
            return Err(CHANGED.into());
        }
        let fields = (
            input,
            self.chain_id,
            self.account,
            self.from,
            self.epoch,
            self.policy_epoch,
            keccak256(&self.rpc),
            &preview,
        );
        let bytes = serde_json::to_vec(&fields).map_err(|_| CHANGED)?;
        preview.review_id = Some(keccak256(bytes).to_string());
        Ok(preview)
    }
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
    target.finish(result, hash)
}

#[tauri::command]
pub(crate) async fn preview_send(
    token: String,
    to: String,
    amount: String,
    chain_id: u64,
    account: u32,
) -> Result<SimulationPreview, String> {
    let chain = active_chain();
    if chain.chain_id != chain_id {
        return Err(CHANGED.into());
    }
    let target = Target::read(chain_id, account)?;
    let result = simulate(
        &target.rpc,
        target.from,
        chain,
        KIND_TRANSFER,
        &token,
        &to,
        &amount,
    )
    .await
    .unwrap_or_else(|e| SimulationPreview::blocked(e, false));
    let mut preview = target.finish(result, (&token, &to, &amount))?;
    if preview.status == super::SimulationStatus::Ok {
        let check = crate::similar::check_similar_address(to.clone(), chain_id, account)?;
        preview.review_id = Some(ipc::review::compute_send_review_id(
            chain_id,
            account,
            &token,
            &crate::policy::normalize_evm_address(&to)?,
            amount.trim(),
            &check,
        ));
    }
    Ok(preview)
}
