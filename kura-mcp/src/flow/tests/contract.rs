use super::{sample_request, x402, FetchRequest};
use crate::chain::{ChainConfig, BASE_MAINNET, BASE_SEPOLIA};
use alloy::primitives::{Address, Signature, B256, U256};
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
    hash: B256,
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
        "extra": {"name": chain.usdc_eip712_name, "version": "2", "tag": "seller"}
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
        let required = requirement(chain, version, url);
        let (header, response) = match version {
            1 => ("X-PAYMENT", "X-PAYMENT-RESPONSE"),
            2 => ("PAYMENT-SIGNATURE", "PAYMENT-RESPONSE"),
            _ => unreachable!(),
        };
        let signer = PrivateKeySigner::random();
        let order = TransferWithAuthorization {
            from: signer.address(),
            to: PAY_TO.parse().unwrap(),
            value: U256::from(1_234_567),
            validAfter: U256::from(1_700_000_000),
            validBefore: U256::from(1_700_000_060),
            nonce: alloy::primitives::keccak256(signer.address()),
        };
        let domain = eip712_domain! {
            name: chain.usdc_eip712_name,
            version: "2",
            chain_id: chain.chain_id,
            verifying_contract: chain.usdc_address,
        };
        let hash = order.eip712_signing_hash(&domain);
        let payload = json!({
            "signature": signer.sign_hash_sync(&hash).unwrap().to_string(),
            "authorization": {
                "from": signer.address().to_string(), "to": PAY_TO, "value": "1234567",
                "validAfter": "1700000000", "validBefore": "1700000060", "nonce": order.nonce
            }
        });
        Self {
            required,
            payload,
            header,
            response,
            signer: signer.address(),
            hash,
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
        let sig: Signature = actual["payload"]["signature"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            sig.recover_address_from_prehash(&self.hash).unwrap(),
            self.signer
        );
    }
}

#[test]
fn signed_base_requests_match_both_wire_formats() {
    let url = "https://example.com/search?q=1";
    let client = reqwest::Client::new();
    for chain in [BASE_SEPOLIA, BASE_MAINNET] {
        for version in [1, 2] {
            let case = Contract::new(chain, version, url);
            let required = parse(&case.required);
            let req = x402::pick_requirement_for(&required, &chain).unwrap();
            assert_eq!(req.pay_to, PAY_TO);
            assert_eq!(req.amount, "1234567");
            let payment = serde_json::from_value(case.payload.clone()).unwrap();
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
