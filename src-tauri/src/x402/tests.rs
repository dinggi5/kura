use crate::chain::TransferWithAuthorization;
use alloy::primitives::Address;

async fn sign_authorization(
    signer: &PrivateKeySigner,
    to: Address,
    value: U256,
    signed_at: u64,
    nonce: B256,
) -> Result<X402Payment, String> {
    let draft = AuthorizationDraft {
        from: signer.address(),
        to,
        value,
        valid_after: U256::ZERO,
        valid_before: U256::from(signed_at + DEFAULT_VALID_SECS),
        nonce,
    };
    let bytes = sign::sign(signer, &draft)?;
    Ok(sign::payment(&draft, &bytes))
}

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
        contract["payments"][chain.chain_id.to_string()] = serde_json::to_value(payment).unwrap();
    }
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "../../../packages/kura-shared/fixtures/x402_contract.json"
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

#[test]
fn autopay_handoff_is_not_recorded_as_a_blocked_payment() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("x402-handoff-log");
    crate::wallet::fixture_wallet();
    let to = "0x4444444444444444444444444444444444444444";
    log_blocked("USDC", to, "1", crate::session::NEEDS_PASSWORD);
    assert!(crate::history::get_history(None).unwrap().is_empty());
    log_blocked("USDC", to, "1", "over the limit");
    let rows = crate::history::get_history(None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "blocked");
    assert!(!rows[0].auto);

    let tag = AgentTag {
        agent: "claude-code".into(),
        project: "port-report".into(),
        mandate: "m-1-abcd".into(),
    };
    let (origin, hash) = normalize_resource_url("https://api.example/v1/query").unwrap();
    log_blocked_unless_handoff(
        "USDC",
        to,
        "2",
        "[AI 예산 밖] 한도 초과",
        Some((&origin, &hash)),
        Some(&tag),
    );
    let no_mandate = tag.without_mandate();
    log_blocked_unless_handoff(
        "USDC",
        to,
        "3",
        "전역 하루 한도 초과",
        Some((&origin, &hash)),
        Some(&no_mandate),
    );
    let rows = crate::history::get_history(None).unwrap();
    let mandate_blocked = rows
        .iter()
        .find(|e| e.agent == "claude-code" && e.amount == "2")
        .expect("위임장 차단 내역이 기록되어야 한다");
    assert_eq!(mandate_blocked.status, "blocked");
    assert_eq!(mandate_blocked.project, "port-report");
    assert_eq!(mandate_blocked.mandate, "m-1-abcd");
    assert_eq!(mandate_blocked.origin, "https://api.example");
    assert_eq!(mandate_blocked.target_hash, hash);

    let global_blocked = rows
        .iter()
        .find(|e| e.agent == "claude-code" && e.amount == "3")
        .expect("전역 한도 차단 내역이 기록되어야 한다");
    assert_eq!(global_blocked.status, "blocked");
    assert_eq!(global_blocked.project, "port-report");
    assert_eq!(
        global_blocked.mandate, "",
        "위임장과 무관한 전역 차단은 mandate 표지를 비워야 한다"
    );
    assert_eq!(global_blocked.origin, "https://api.example");
}
