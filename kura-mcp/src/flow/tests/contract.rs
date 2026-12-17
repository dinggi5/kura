use super::{sample_request, x402, FetchRequest};
use crate::chain::{ChainConfig, BASE_MAINNET, BASE_SEPOLIA};
use alloy::primitives::{address, Address, Signature, U256};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use alloy::sol;
use alloy::sol_types::{eip712_domain, SolStruct};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};

sol! {
    struct TransferWithAuthorization {
        address from;
        address to;
        uint256 value;
        uint256 validAfter;
        uint256 validBefore;
        bytes32 nonce;
    }
}

pub(super) const PAY_TO: &str = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";

pub(super) struct Contract {
    pub required: Value,
    pub payload: Value,
    pub header: &'static str,
    pub response: &'static str,
    pub signer: Address,
    chain_id: u64,
    signed_at: u64,
}

pub(super) fn requirement(chain: ChainConfig, version: u8, url: &str) -> Value {
    let (v1, v2) = match chain.chain_id {
        8453 => ("base", "eip155:8453"),
        84532 => ("base-sepolia", "eip155:84532"),
        _ => unreachable!(),
    };
    let mut offer = json!({
        "scheme": "exact", "payTo": PAY_TO, "asset": chain.usdc_address,
        "maxTimeoutSeconds": 60,
        "extra": {"name": chain.usdc_eip712_name, "version": chain.usdc_eip712_version, "tag": "seller"}
    });
    if version == 1 {
        offer["network"] = json!(v1);
        offer["maxAmountRequired"] = json!("1234567");
        offer["resource"] = json!(url);
        json!({"x402Version": 1, "accepts": [offer]})
    } else {
        offer["network"] = json!(v2);
        offer["amount"] = json!("1234567");
        json!({"x402Version": 2, "resource": {"url": url, "tag": "data"}, "accepts": [offer]})
    }
}

fn parse(required: &Value) -> x402::PaymentRequired {
    let body = required.to_string();
    if required["x402Version"] == 1 {
        x402::parse_required(None, &body).unwrap()
    } else {
        x402::parse_required(Some(&B64.encode(body)), "{}").unwrap()
    }
}

#[cfg(unix)]
pub(super) fn challenge(required: &Value) -> String {
    let body = required.to_string();
    if required["x402Version"] == 1 {
        super::http("402 Payment Required", "", &body)
    } else {
        super::http(
            "402 Payment Required",
            &format!("PAYMENT-REQUIRED: {}\r\n", B64.encode(body)),
            "{}",
        )
    }
}

impl Contract {
    pub fn new(chain: ChainConfig, version: u8, url: &str) -> Self {
        let signer = PrivateKeySigner::random();
        let signed_at = crate::payment::now_secs();
        let order = TransferWithAuthorization {
            from: signer.address(),
            to: PAY_TO.parse().unwrap(),
            value: U256::from(1_234_567),
            validAfter: U256::ZERO,
            validBefore: U256::from(signed_at.saturating_add(600)),
            nonce: alloy::primitives::keccak256(signer.address()),
        };
        let domain = eip712_domain! {
            name: chain.usdc_eip712_name,
            version: chain.usdc_eip712_version,
            chain_id: chain.chain_id,
            verifying_contract: chain.usdc_address,
        };
        let hash = order.eip712_signing_hash(&domain);
        let payload = json!({
            "signature": signer.sign_hash_sync(&hash).unwrap().to_string(),
            "authorization": {
                "from": order.from.to_string(), "to": order.to.to_string(), "value": order.value.to_string(),
                "validAfter": order.validAfter.to_string(), "validBefore": order.validBefore.to_string(),
                "nonce": order.nonce.to_string()
            }
        });
        Self::from_payload(chain, version, url, payload, signer.address(), signed_at)
    }

    fn from_payload(
        chain: ChainConfig,
        version: u8,
        url: &str,
        payload: Value,
        signer: Address,
        signed_at: u64,
    ) -> Self {
        let (header, response) = match version {
            1 => ("X-PAYMENT", "X-PAYMENT-RESPONSE"),
            2 => ("PAYMENT-SIGNATURE", "PAYMENT-RESPONSE"),
            _ => unreachable!(),
        };
        Self {
            required: requirement(chain, version, url),
            payload,
            header,
            response,
            signer,
            chain_id: chain.chain_id,
            signed_at,
        }
    }

    pub fn verify(&self, header: &str) {
        let offer = &self.required["accepts"][0];
        let expected = if self.required["x402Version"] == 1 {
            json!({"x402Version": 1, "scheme": "exact", "network": offer["network"], "payload": self.payload})
        } else {
            json!({"x402Version": 2, "resource": self.required["resource"], "accepted": offer, "payload": self.payload})
        };
        assert_eq!(header, B64.encode(expected.to_string()));
        let actual: Value = serde_json::from_slice(&B64.decode(header).unwrap()).unwrap();
        assert_eq!(actual, expected);
        let payment: x402::X402Payment = serde_json::from_value(actual["payload"].clone()).unwrap();
        let auth = payment.authorization;
        assert_eq!(auth.from, self.signer.to_string());
        assert_eq!(auth.to, PAY_TO);
        assert_eq!(auth.value, "1234567");
        assert_eq!(auth.valid_after, "0");
        assert_eq!(auth.valid_before, (self.signed_at + 600).to_string());

        // MCP 설정이 GUI와 달라지면 검증에 실패하도록 도메인을 독립적으로 고정한다.
        let (name, asset) = match self.chain_id {
            84532 => (
                "USDC",
                address!("0x036CbD53842c5426634e7929541eC2318f3dCF7e"),
            ),
            8453 => (
                "USD Coin",
                address!("0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
            ),
            _ => unreachable!(),
        };
        assert_eq!(offer["asset"], json!(asset));
        assert_eq!(offer["extra"]["name"], name);
        assert_eq!(offer["extra"]["version"], "2");
        let domain = eip712_domain! {
            name: name,
            version: "2",
            chain_id: self.chain_id,
            verifying_contract: asset,
        };
        let order = TransferWithAuthorization {
            from: auth.from.parse().unwrap(),
            to: auth.to.parse().unwrap(),
            value: auth.value.parse().unwrap(),
            validAfter: auth.valid_after.parse().unwrap(),
            validBefore: auth.valid_before.parse().unwrap(),
            nonce: auth.nonce.parse().unwrap(),
        };
        let hash = order.eip712_signing_hash(&domain);
        let bytes = alloy::hex::decode(payment.signature.strip_prefix("0x").unwrap()).unwrap();
        assert_eq!(bytes.len(), 65);
        assert!(matches!(bytes[64], 27 | 28));
        let sig = Signature::try_from(bytes.as_slice()).unwrap();
        assert_eq!(
            sig.recover_address_from_prehash(&hash).unwrap(),
            self.signer
        );
    }
}

#[test]
fn shared_gui_payments_match_both_wire_formats() {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../packages/kura-shared/fixtures/x402_contract.json"
    ))
    .unwrap();
    let signer = address!("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
    let signed_at = contract["signedAt"].as_u64().unwrap();
    for chain in [BASE_SEPOLIA, BASE_MAINNET] {
        let payload = &contract["payments"][chain.chain_id.to_string()];
        let payment: x402::X402Payment = serde_json::from_value(payload.clone()).unwrap();
        for version in [1, 2] {
            let case = Contract::from_payload(
                chain,
                version,
                "https://example.com",
                payload.clone(),
                signer,
                signed_at,
            );
            let required = parse(&case.required);
            let req = x402::pick_requirement_for(&required, &chain).unwrap();
            x402::verify_authorization(&req, &payment, &case.signer.to_string(), &chain).unwrap();
            let sub = required.build_submission(&req, &payment).unwrap();
            assert_eq!(sub.header_name, case.header);
            assert_eq!(sub.response_header, case.response);
            case.verify(&sub.value);
        }
    }
}

#[test]
fn signed_base_requests_match_both_wire_formats() {
    let url = "https://example.com/search?q=1";
    let client = reqwest::Client::new();
    for (chain, id) in [(BASE_SEPOLIA, 84532), (BASE_MAINNET, 8453)] {
        assert_eq!(chain.chain_id, id);
        for version in [1, 2] {
            let case = Contract::new(chain, version, url);
            let required = parse(&case.required);
            let req = x402::pick_requirement_for(&required, &chain).unwrap();
            assert_eq!(req.pay_to, PAY_TO);
            assert_eq!(req.amount, "1234567");
            let payment = serde_json::from_value(case.payload.clone()).unwrap();
            x402::verify_authorization(&req, &payment, &case.signer.to_string(), &chain).unwrap();
            let sub = required.build_submission(&req, &payment).unwrap();
            assert_eq!(
                (sub.header_name, sub.response_header),
                (case.header, case.response)
            );
            for request in [FetchRequest::get(), sample_request()] {
                let paid = request
                    .apply(&client, url)
                    .header(sub.header_name, &sub.value)
                    .build()
                    .unwrap();
                assert_eq!(paid.method(), request.method);
                assert_eq!(
                    paid.body().and_then(reqwest::Body::as_bytes),
                    request.body.as_deref()
                );
                case.verify(paid.headers()[case.header].to_str().unwrap());
            }
        }
    }
}

pub(super) fn retired_offers(offer: &Value) -> Vec<Value> {
    let mut direct = offer.clone();
    direct["scheme"] = json!("x402-direct");
    let mut broadcast = offer.clone();
    broadcast["extra"]["assetTransferMethod"] = json!("eip3009-client-broadcast");
    let mut retired = vec![direct, broadcast];
    for network in ["eip155:5042", "eip155:5042002"] {
        let mut arc = offer.clone();
        arc["network"] = json!(network);
        retired.push(arc);
    }
    retired
}

#[test]
fn retired_offers_never_win_even_when_listed_first() {
    for chain in [BASE_SEPOLIA, BASE_MAINNET] {
        for version in [1, 2] {
            let mut required = requirement(chain, version, "https://example.com");
            let valid = required["accepts"][0].clone();
            required["accepts"] = json!(retired_offers(&valid));
            assert!(x402::pick_requirement_for(&parse(&required), &chain).is_err());
            required["accepts"]
                .as_array_mut()
                .unwrap()
                .push(valid.clone());
            assert_eq!(
                x402::pick_requirement_for(&parse(&required), &chain)
                    .unwrap()
                    .raw,
                valid
            );
        }
    }
}

#[test]
fn preflight_rejects_substituted_signer_terms_domain_and_signature() {
    let case = Contract::new(BASE_SEPOLIA, 2, "https://pay.example");
    let required = parse(&case.required);
    let mut req = x402::pick_requirement_for(&required, &BASE_SEPOLIA).unwrap();
    let payment: x402::X402Payment = serde_json::from_value(case.payload).unwrap();
    let signer = case.signer.to_string();
    let verify =
        |p: &x402::X402Payment| x402::verify_authorization(&req, p, &signer, &BASE_SEPOLIA);
    verify(&payment).unwrap();
    for field in [
        "from",
        "to",
        "value",
        "validAfter",
        "validBefore",
        "nonce",
        "signature",
    ] {
        let mut v = serde_json::to_value(&payment).unwrap();
        match field {
            "signature" => v[field] = json!(format!("0x{}1b", "00".repeat(64))),
            "from" => v["authorization"][field] = json!(PAY_TO),
            "to" => v["authorization"][field] = json!(signer),
            "nonce" => v["authorization"][field] = json!(format!("0x{}", "11".repeat(32))),
            _ => v["authorization"][field] = json!("19"),
        }
        assert!(
            verify(&serde_json::from_value(v).unwrap()).is_err(),
            "{field}"
        );
    }
    assert!(x402::verify_authorization(&req, &payment, PAY_TO, &BASE_SEPOLIA).is_err());
    let mut chain = BASE_SEPOLIA;
    chain.chain_id = BASE_MAINNET.chain_id;
    assert!(x402::verify_authorization(&req, &payment, &signer, &chain).is_err());
    req.raw["extra"]["chainId"] = json!(BASE_MAINNET.chain_id);
    assert!(x402::verify_authorization(&req, &payment, &signer, &BASE_SEPOLIA).is_err());
    req.raw["extra"]["chainId"] = json!(BASE_SEPOLIA.chain_id);
    req.raw["asset"] = json!(BASE_MAINNET.usdc_address);
    assert!(x402::verify_authorization(&req, &payment, &signer, &BASE_SEPOLIA).is_err());
}
