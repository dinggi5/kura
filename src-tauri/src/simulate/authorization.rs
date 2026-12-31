// 인가 서명은 로컬 검증 함수만 받는다. RPC에서는 일반 transfer만 대리 호출한다.
use super::{
    eval,
    multicall::{call3, decode_bool_false, decode_word},
    rpc::pinned,
    transfer::{check_call, decode_usdc_state, usdc_state_calls},
    validate_chain, validate_payment, SimError, SimulationPreview,
};
use crate::chain::{ChainConfig, TransferWithAuthorization, IEIP3009, IERC20};
use crate::transfer::prepare::{Asset, Intent};
use alloy::primitives::{Address, Signature, B256, U256};
use alloy::sol_types::{eip712_domain, Eip712Domain, SolStruct};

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
) -> Result<SimulationPreview, SimError> {
    validate_payment(intent.from, intent.to, intent.amount)?;
    pinned(url, chain, |at| async move {
        let usdc = chain.usdc_address;
        let mut calls = usdc_state_calls(chain, intent);
        calls.push(call3(usdc, IERC20::DOMAIN_SEPARATORCall {}));
        if let Some((draft, _)) = signing {
            let nonce = draft.nonce;
            calls.push(call3(
                usdc,
                IEIP3009::authorizationStateCall {
                    authorizer: draft.from,
                    nonce,
                },
            ));
        }
        let (delegated, res) = tokio::join!(at.has_code(intent.from), at.aggregate3(calls));
        if delegated? {
            return Err(SimError::failed("DELEGATED_ACCOUNT"));
        }
        let res = res?;
        let (sender, recipient) = decode_usdc_state(&at, usdc, intent, &res[..5]).await?;
        if decode_word(&res[5])? != U256::from_be_bytes(domain(chain).separator().0) {
            return Err(SimError::mismatch("DOMAIN_SEPARATOR"));
        }
        if let Some((draft, now)) = signing {
            draft.check_time(at.head.timestamp, now)?;
            decode_bool_false(&res[6], "AUTHORIZATION_USED")?;
        }
        // 표준 x402(EIP-3009)는 오프체인 서명이므로 대리 transfer 시뮬레이션에 ERC-8021 접미사를 섞지 않는다.
        check_call(&at, &intent.plain_request(chain), Asset::Usdc).await?;
        let changes = eval::usdc(sender, recipient, intent.amount, None)?;
        Ok(SimulationPreview::success(&at.head, changes, None))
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
}

pub(crate) async fn simulate_x402_presign(
    rpc_url: &str,
    chain: ChainConfig,
    draft: &AuthorizationPrecheck,
    local_now: u64,
) -> Result<SimulationPreview, SimError> {
    let intent = Intent {
        asset: Asset::Usdc,
        from: draft.from,
        to: draft.to,
        amount: draft.value,
    };
    precheck(rpc_url, chain, intent, Some((*draft, local_now))).await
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
