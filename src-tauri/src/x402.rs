// x402 EIP-3009 오프체인 서명(transferWithAuthorization).
//
// 페이실리테이터가 온체인 정산을 대행하므로 서명 자체가 USDC 인출 권한 부여에 해당한다.
// 일반 송금과 동일하게 긴급 잠금·단일/일일 한도를 적용하고 서명 전 한도를 선예약한다.

use crate::i18n::{tf, ts};
use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::OsRng;
use alloy::primitives::{Address, B256, U256};
use alloy::signers::local::PrivateKeySigner;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::chain::{active_chain, TransferWithAuthorization};
use crate::finance::{FinancePermit, FINANCE_GATE};
use crate::history::log_attempt;
use crate::limits::{parse_limit_usdc, parse_usdc_nonneg, refund_reservation, reserve_spend};
use crate::lock::is_locked;
use crate::policy::WalletOwner;
use crate::settings::read_settings;
use crate::store::now_secs;
use crate::transfer::parse_to_addr;
use crate::trusted::trust_addr_for_owner;
use crate::wallet::unlock_signer;

/// x402 결제 페이로드의 EIP-3009 인가 필드.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct X402Authorization {
    pub(crate) from: String,
    pub(crate) to: String,
    /// USDC 최소 단위(6 decimals) 정수 문자열.
    pub(crate) value: String,
    #[serde(rename = "validAfter")]
    pub(crate) valid_after: String,
    #[serde(rename = "validBefore")]
    pub(crate) valid_before: String,
    /// 재생 방지용 32바이트 랜덤 nonce("0x..").
    pub(crate) nonce: String,
}

/// 지갑이 생성하는 x402 결제 페이로드(서명 + 인가).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct X402Payment {
    /// 65바이트 r||s||v 서명("0x..").
    pub(crate) signature: String,
    pub(crate) authorization: X402Authorization,
}

/// x402 인가의 고정 유효 시간(초). `confirm` 모듈이 온체인 만료 판정에 동일한 값을 사용한다.
pub(crate) const DEFAULT_VALID_SECS: u64 = 600;

fn random_nonce() -> B256 {
    let mut nonce_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut nonce_bytes);
    B256::from(nonce_bytes)
}

/// EIP-3009 인가에 EIP-712 서명을 생성한다(잠금·한도 검사 없는 순수 서명 연산).
async fn sign_authorization(
    signer: &PrivateKeySigner,
    to: Address,
    value: U256,
    signed_at: u64,
    nonce: B256,
) -> Result<X402Payment, String> {
    use alloy::signers::Signer;
    use alloy::sol_types::{eip712_domain, SolStruct};

    let chain = active_chain();
    let domain = eip712_domain! {
        name: chain.usdc_eip712_name,
        version: chain.usdc_eip712_version,
        chain_id: chain.chain_id,
        verifying_contract: chain.usdc_address,
    };

    let valid_after = U256::ZERO;
    let valid_before = U256::from(signed_at.saturating_add(DEFAULT_VALID_SECS));

    let auth = TransferWithAuthorization {
        from: signer.address(),
        to,
        value,
        validAfter: valid_after,
        validBefore: valid_before,
        nonce,
    };

    let hash = auth.eip712_signing_hash(&domain);
    let sig = signer
        .sign_hash(&hash)
        .await
        .map_err(|e| tf!("서명 실패: {e}", "Couldn't sign: {e}"))?;

    // EIP-3009 ecrecover가 기대하는 65바이트 r||s||v (v=27/28) 형식.
    let mut sig_bytes = [0u8; 65];
    sig_bytes[..32].copy_from_slice(&sig.r().to_be_bytes::<32>());
    sig_bytes[32..64].copy_from_slice(&sig.s().to_be_bytes::<32>());
    sig_bytes[64] = 27 + sig.v() as u8;

    Ok(X402Payment {
        signature: format!("0x{}", alloy::hex::encode(sig_bytes)),
        authorization: X402Authorization {
            from: signer.address().to_string(),
            to: to.to_string(),
            value: value.to_string(),
            valid_after: valid_after.to_string(),
            valid_before: valid_before.to_string(),
            nonce: nonce.to_string(),
        },
    })
}

/// 비밀번호로 서명자를 복호화해 x402 EIP-3009 인가에 서명한다.
/// Tauri 커맨드로 노출하지 않고 승인 경로(`approve_payment`)만 거치며, 유효 시간은 항상 `DEFAULT_VALID_SECS`로 고정한다
/// (임의의 긴 유효 시간이 섞이면 `confirm` 모듈이 미만료 인가를 만료로 오판해 환불할 수 있다).
pub(crate) async fn sign_x402_approved(
    permit: &FinancePermit<'_>,
    password: String,
    to: String,
    amount_usdc: String,
) -> Result<X402Payment, String> {
    let password = Zeroizing::new(password);
    let (owner, signer) = match unlock_signer(&password) {
        Ok(s) => s,
        Err(e) => {
            log_attempt("USDC", to.trim(), amount_usdc.trim(), "failed", &e);
            return Err(e);
        }
    };
    let to_addr = to.clone();
    let payment = do_sign_x402(permit, &owner, false, &signer, to, amount_usdc).await?;
    let _ = trust_addr_for_owner(active_chain().chain_id, &owner, &to_addr);
    validate_release(permit, false)?;
    Ok(payment)
}

pub(crate) fn validate_release(
    permit: &FinancePermit<'_>,
    require_session: bool,
) -> Result<(), String> {
    if is_locked() {
        return Err(crate::finance::GateError::EmergencyLocked.user_message());
    }
    FINANCE_GATE
        .validate_before_commit(permit, require_session)
        .map_err(|e| e.user_message())
}

pub(crate) async fn do_sign_x402(
    permit: &FinancePermit<'_>,
    owner: &WalletOwner,
    require_session: bool,
    signer: &PrivateKeySigner,
    to: String,
    amount_usdc: String,
) -> Result<X402Payment, String> {
    let dec = active_chain().usdc_decimals;
    let amt = amount_usdc.trim();
    let value: U256 = parse_usdc_nonneg(amt, dec)?;
    if value.is_zero() {
        return Err(ts!(
            "0보다 큰 금액을 입력하세요",
            "Enter an amount greater than 0"
        )
        .into());
    }
    let to_addr = parse_to_addr(&to)?;
    let to = to.trim();

    if is_locked() {
        log_attempt(
            "USDC",
            to,
            amt,
            "blocked",
            ts!("긴급 잠금 (x402 서명)", "Emergency lock (x402 signature)"),
        );
        return Err(ts!(
            "긴급 잠금이 켜져 있어 결제가 차단됐어요. 해제 후 다시 시도하세요.",
            "Emergency lock is on, so the payment was blocked. Turn it off and try again."
        )
        .into());
    }

    // 단일·일일 한도 검사 및 선예약(서명도 인출 권한 부여이므로 송금과 동일하게 적용).
    let chain = active_chain();
    let limits = read_settings().limits_for(chain.chain_id);
    let single: U256 = parse_limit_usdc(&limits.single_usdc, dec, chain.testnet)?;
    let daily: U256 = parse_limit_usdc(&limits.daily_usdc, dec, chain.testnet)?;
    let reservation = match reserve_spend(permit, owner, "USDC", value, single, daily, dec).await {
        Ok(d) => d,
        Err(e) => {
            log_attempt("USDC", to, amt, "blocked", &e);
            return Err(e);
        }
    };

    if let Err(e) = validate_release(permit, require_session) {
        refund_reservation(&reservation).await;
        log_attempt("USDC", to, amt, "blocked", &e);
        return Err(e);
    }
    let payment = match sign_authorization(signer, to_addr, value, now_secs(), random_nonce()).await
    {
        Ok(p) => p,
        Err(e) => {
            refund_reservation(&reservation).await;
            log_attempt("USDC", to, amt, "failed", &e);
            return Err(e);
        }
    };

    if let Err(e) = validate_release(permit, require_session) {
        refund_reservation(&reservation).await;
        log_attempt("USDC", to, amt, "blocked", &e);
        return Err(e);
    }
    // 서명 내역을 저장하지 못하면 서명을 반환하지 않는다(기록 없는 서명은 중복 결제 감지를 우회함).
    // Err(None)은 미기록이므로 즉시 환불하고, Err(Some)은 파일에 남아 있으므로 이중 환불을 피하기 위해
    // 만료 후 confirm.rs의 1회 환불(`refund_once`)에 맡긴다.
    if let Err(row) = crate::history::log_signed(
        &payment.authorization.from,
        "USDC",
        to,
        amt,
        &payment.authorization.nonce,
        &reservation,
    ) {
        if row.is_none() {
            refund_reservation(&reservation).await;
        }
        return Err(ts!(
            "결제 기록을 저장하지 못해 서명을 보내지 않았어요. 아무것도 결제하지 않았습니다 — 디스크 공간을 확인하고 다시 시도하세요.",
            "Couldn't save the payment record, so the signature wasn't sent. Nothing was paid — check disk space and try again."
        )
        .into());
    }

    // 기록이 남은 뒤에는 만료 확인 경로에서만 환불한다.
    validate_release(permit, require_session)?;
    Ok(payment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::IERC20;
    use alloy::primitives::address;
    use alloy::providers::ProviderBuilder;

    fn test_signer() -> PrivateKeySigner {
        "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"
            .parse()
            .unwrap()
    }

    #[tokio::test]
    async fn gui_payments_match_shared_x402_contract() {
        use crate::chain::{with_pinned_chain, BASE_MAINNET, BASE_SEPOLIA};
        use serde_json::json;

        let signer = test_signer();
        let to = address!("0x209693Bc6afc0C5328bA36FaF03C514EF312287C");
        let signed_at = 1_700_000_000;
        let nonce = B256::repeat_byte(0x42);
        let mut contract = json!({"signedAt": signed_at, "payments": {}});
        for chain in [BASE_SEPOLIA, BASE_MAINNET] {
            let payment = with_pinned_chain(
                chain.chain_id,
                sign_authorization(&signer, to, U256::from(1_234_567), signed_at, nonce),
            )
            .await
            .unwrap();
            contract["payments"][chain.chain_id.to_string()] =
                serde_json::to_value(payment).unwrap();
        }
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../packages/kura-shared/fixtures/x402_contract.json"
        ))
        .unwrap();
        assert_eq!(contract, expected);
    }

    // TransferWithAuthorization의 EIP-712 타입해시가 EIP-3009 표준과 일치하는지 검증한다.
    #[test]
    fn x402_eip3009_type_hash_matches_standard() {
        use alloy::primitives::{b256, keccak256};
        use alloy::sol_types::SolStruct;
        let expected = b256!("0x7c7c6cdb67a18743f49ec6fa9b35f50d52ed05cbed4cc592e13b44501c1a2267");
        let got = keccak256(TransferWithAuthorization::eip712_encode_type().as_bytes());
        assert_eq!(got, expected);
    }

    // 생성한 EIP-3009 서명에서 서명자 주소가 복구되고 nonce가 매번 달라지는지 검증한다.
    #[tokio::test]
    async fn x402_signature_recovers_to_signer() {
        use alloy::sol_types::{eip712_domain, SolStruct};

        let signer = test_signer();
        let to = address!("0x209693Bc6afc0C5328bA36FaF03C514EF312287C");
        let value = U256::from(10_000u64);
        let payment = sign_authorization(&signer, to, value, now_secs(), random_nonce())
            .await
            .unwrap();

        assert_eq!(payment.authorization.from, signer.address().to_string());
        assert_eq!(payment.authorization.value, "10000");
        assert_eq!(payment.authorization.valid_after, "0");
        assert!(payment.signature.starts_with("0x"));
        assert_eq!(payment.signature.len(), 2 + 130);

        let chain = active_chain();
        let domain = eip712_domain! {
            name: chain.usdc_eip712_name,
            version: chain.usdc_eip712_version,
            chain_id: chain.chain_id,
            verifying_contract: chain.usdc_address,
        };
        let nonce: B256 = payment.authorization.nonce.parse().unwrap();
        let valid_before: U256 = payment.authorization.valid_before.parse().unwrap();
        let auth = TransferWithAuthorization {
            from: signer.address(),
            to,
            value,
            validAfter: U256::ZERO,
            validBefore: valid_before,
            nonce,
        };
        let hash = auth.eip712_signing_hash(&domain);
        let sig: alloy::primitives::Signature = payment.signature.parse().unwrap();
        let recovered = sig.recover_address_from_prehash(&hash).unwrap();
        assert_eq!(recovered, signer.address());
        assert_ne!(random_nonce(), random_nonce());
    }

    // Base Sepolia와 Base 메인넷 USDC 컨트랙트의 온체인 DOMAIN_SEPARATOR()와 로컬 도메인이 일치하는지 검증한다.
    #[tokio::test]
    #[ignore = "네트워크 필요 (Base Sepolia + Base 메인넷 공개 RPC)"]
    async fn x402_domain_matches_usdc_onchain() {
        use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
        use alloy::sol_types::{eip712_domain, Eip712Domain};

        for chain in [BASE_SEPOLIA, BASE_MAINNET] {
            let domain: Eip712Domain = eip712_domain! {
                name: chain.usdc_eip712_name,
                version: chain.usdc_eip712_version,
                chain_id: chain.chain_id,
                verifying_contract: chain.usdc_address,
            };
            let local = domain.separator();

            let provider = ProviderBuilder::new()
                .connect(chain.default_rpc)
                .await
                .expect("RPC 연결");
            let usdc = IERC20::new(chain.usdc_address, &provider);
            let onchain = usdc
                .DOMAIN_SEPARATOR()
                .call()
                .await
                .expect("DOMAIN_SEPARATOR 조회");
            println!(
                "chain {} : local = {local}  onchain = {onchain}",
                chain.chain_id
            );
            assert_eq!(local, onchain, "체인 {} 도메인 불일치", chain.chain_id);
        }
    }
}
