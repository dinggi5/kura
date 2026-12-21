use super::{active_chain, AuthorizationDraft, PrivateKeySigner, X402Authorization, X402Payment};
use crate::{
    chain::TransferWithAuthorization, i18n::tf,
    simulate::authorization::verify_local_x402_signature,
};
use alloy::{
    signers::SignerSync,
    sol_types::{eip712_domain, SolStruct},
};
use zeroize::Zeroizing;

pub(super) fn sign(
    signer: &PrivateKeySigner,
    draft: &AuthorizationDraft,
) -> Result<Zeroizing<[u8; 65]>, String> {
    let chain = active_chain();
    let domain = eip712_domain! {
        name: chain.usdc_eip712_name,
        version: chain.usdc_eip712_version,
        chain_id: chain.chain_id,
        verifying_contract: chain.usdc_address,
    };
    let auth = TransferWithAuthorization {
        from: draft.from,
        to: draft.to,
        value: draft.value,
        validAfter: draft.valid_after,
        validBefore: draft.valid_before,
        nonce: draft.nonce,
    };
    let sig = signer
        .sign_hash_sync(&auth.eip712_signing_hash(&domain))
        .map_err(|e| tf!("서명하지 못했습니다: {e}", "Couldn't sign: {e}"))?;
    let bytes = Zeroizing::new(sig.as_bytes());
    verify_local_x402_signature(
        chain,
        draft.from,
        draft.to,
        draft.value,
        draft.valid_after,
        draft.valid_before,
        draft.nonce,
        &bytes,
    )?;
    Ok(bytes)
}

pub(super) fn payment(draft: &AuthorizationDraft, bytes: &[u8; 65]) -> X402Payment {
    X402Payment {
        signature: alloy::hex::encode_prefixed(bytes),
        authorization: X402Authorization {
            from: draft.from.to_string(),
            to: draft.to.to_string(),
            value: draft.value.to_string(),
            valid_after: draft.valid_after.to_string(),
            valid_before: draft.valid_before.to_string(),
            nonce: draft.nonce.to_string(),
        },
    }
}
