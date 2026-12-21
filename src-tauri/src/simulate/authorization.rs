// 인가 서명은 로컬 검증 함수만 받는다. RPC에서는 일반 transfer만 대리 호출한다.
use super::{
    eval,
    local::{self, LocalState},
    rpc::pinned,
    transfer::{check_call, require_false, usdc_state},
    validate_chain, validate_payment, SimError, SimulationPreview,
};
use crate::chain::{ChainConfig, TransferWithAuthorization, IEIP3009, IERC20};
use crate::transfer::prepare::{Asset, Intent};
use alloy::primitives::{Address, Signature, B256, U256};
use alloy::sol_types::{eip712_domain, Eip712Domain, SolCall, SolStruct};

#[derive(Clone, Copy)]
pub(crate) struct AuthorizationPrecheck {
    pub from: Address,
    pub to: Address,
    pub value: U256,
    pub valid_after: U256,
    pub valid_before: U256,
    pub nonce: B256,
}

fn domain(chain: ChainConfig) -> Eip712Domain {
    eip712_domain! {
        name: chain.usdc_eip712_name,
        version: chain.usdc_eip712_version,
        chain_id: chain.chain_id,
        verifying_contract: chain.usdc_address,
    }
}

impl AuthorizationPrecheck {
    pub(super) fn check_time(&self, timestamp: u64, local_now: u64) -> Result<(), SimError> {
        let block = U256::from(timestamp);
        if timestamp.abs_diff(local_now) > 60
            || self.valid_after >= block
            || self
                .valid_before
                .checked_sub(block)
                .is_none_or(|left| left < U256::from(60))
        {
            return Err(SimError::failed("AUTHORIZATION_TIME"));
        }
        Ok(())
    }
}

async fn precheck(
    url: &str,
    chain: ChainConfig,
    intent: Intent,
    signing: Option<(AuthorizationPrecheck, u64)>,
) -> Result<(SimulationPreview, LocalState), SimError> {
    validate_payment(intent.from, intent.to, intent.amount)?;
    pinned(url, chain, |at| async move {
        if at.has_code(intent.from).await? {
            return Err(SimError::failed("DELEGATED_ACCOUNT"));
        }
        let usdc = chain.usdc_address;
        let (sender, recipient) = usdc_state(&at, chain, intent).await?;
        let separator = at
            .word(usdc, IERC20::DOMAIN_SEPARATORCall {}.abi_encode())
            .await?;
        let expected = domain(chain).separator();
        if separator != U256::from_be_bytes(expected.0) {
            return Err(SimError::mismatch("DOMAIN_SEPARATOR"));
        }
        if let Some((draft, now)) = signing {
            draft.check_time(at.head.timestamp, now)?;
            let state = IEIP3009::authorizationStateCall {
                authorizer: draft.from,
                nonce: draft.nonce,
            }
            .abi_encode();
            require_false(&at, usdc, state, "AUTHORIZATION_USED").await?;
        }
        check_call(&at, &intent.request(chain), Asset::Usdc).await?;
        let rpc = (sender, recipient);
        let state = match signing {
            Some((draft, _)) => {
                local::authorization_warmup(&at, chain, &draft, rpc, expected).await?
            }
            None => {
                let payment = (intent.from, intent.to, intent.amount);
                local::usdc_transfer(&at, chain, payment, rpc).await?
            }
        };
        let changes = eval::usdc(sender, recipient, intent.amount, None)?;
        Ok((SimulationPreview::success(&at.head, changes, None), state))
    })
    .await
}

pub(crate) async fn simulate_x402_preview(
    rpc_url: &str,
    chain: ChainConfig,
    from: Address,
    to: Address,
    amount: U256,
) -> Result<SimulationPreview, SimError> {
    precheck(
        rpc_url,
        chain,
        Intent {
            asset: Asset::Usdc,
            from,
            to,
            amount,
        },
        None,
    )
    .await
    .map(|(preview, _)| preview)
}

// 서명 뒤 오프라인 실행에 쓸 고정 블록 상태를 돌려준다.
pub(crate) async fn simulate_x402_presign(
    rpc_url: &str,
    chain: ChainConfig,
    draft: &AuthorizationPrecheck,
    local_now: u64,
) -> Result<LocalState, SimError> {
    let intent = Intent {
        asset: Asset::Usdc,
        from: draft.from,
        to: draft.to,
        amount: draft.value,
    };
    precheck(rpc_url, chain, intent, Some((*draft, local_now)))
        .await
        .map(|(_, state)| state)
}

// 실제 서명을 서명 전에 읽어 둔 상태 위에서만 실행한다. 이 단계는 네트워크를 쓰지 않는다.
pub(crate) fn verify_local_x402_execution(
    state: &LocalState,
    chain: ChainConfig,
    draft: &AuthorizationPrecheck,
    sig_bytes: &[u8; 65],
) -> Result<(), String> {
    local::authorized_transfer(state, chain, draft, sig_bytes).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_local_x402_signature(
    chain: ChainConfig,
    from: Address,
    to: Address,
    value: U256,
    valid_after: U256,
    valid_before: U256,
    nonce: B256,
    sig_bytes: &[u8; 65],
) -> Result<(), String> {
    let invalid = || SimError::mismatch("AUTHORIZATION_SIGNATURE").to_string();
    validate_chain(chain)
        .and_then(|()| validate_payment(from, to, value))
        .map_err(|e| e.to_string())?;
    if !matches!(sig_bytes[64], 27 | 28) {
        return Err(invalid());
    }
    let sig = Signature::try_from(sig_bytes.as_slice()).map_err(|_| invalid())?;
    if sig.normalize_s().is_some() {
        return Err(invalid());
    }
    let auth = TransferWithAuthorization {
        from,
        to,
        value,
        validAfter: valid_after,
        validBefore: valid_before,
        nonce,
    };
    let digest = auth.eip712_signing_hash(&domain(chain));
    if sig
        .recover_address_from_prehash(&digest)
        .map_err(|_| invalid())?
        != from
    {
        return Err(invalid());
    }
    Ok(())
}
