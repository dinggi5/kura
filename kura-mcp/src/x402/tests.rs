// x402 프로토콜 파싱·필터링·제출 조립·정산 응답 단위 테스트.

use super::*;
use serde_json::json;

const V1: SettlementExpect<'static> = SettlementExpect {
    protocol_version: 1,
    chain_id: 8453,
    payer: "0xABCDEF1234567890abcdef1234567890abcdef12",
    amount: "10000",
};
const V2: SettlementExpect<'static> = SettlementExpect {
    protocol_version: 2,
    ..V1
};

/// 유효한 32바이트 tx 해시 형식만 통과시킨다.
#[test]
fn tx_hash_shape() {
    let h = format!("0x{}", "aB".repeat(32));
    assert!(is_tx_hash(&h));
    assert!(!is_tx_hash(&h[..65]));
    assert!(!is_tx_hash(&format!("{h}0")));
    assert!(!is_tx_hash(&h.replacen("0x", "0X", 1)));
    assert!(!is_tx_hash(&format!("0x{}", "g".repeat(64))));
    assert!(!is_tx_hash("https://evil.example/0x00"));
}

#[test]
fn settlement_requires_explicit_boolean_success() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "aB".repeat(32));
    for raw in [
        serde_json::json!({"transaction": tx}),
        serde_json::json!({"txHash": tx, "success": null}),
        serde_json::json!({"transaction": tx, "success": "true"}),
        serde_json::json!({"transaction": tx, "success": "false"}),
        serde_json::json!({"transaction": tx, "success": 1}),
        serde_json::json!({"transaction": tx, "success": 0}),
        serde_json::json!({"settled": true}),
        serde_json::json!({"success": true}),
        serde_json::json!({"success": true, "transaction": format!(" {tx}")}),
        serde_json::json!({"success": true, "transaction": "0x1"}),
    ] {
        let header = B64.encode(raw.to_string());
        assert_eq!(classify_settlement(true, &header, &V1), Unverified, "{raw}");
    }
    for header in ["", "%%%", &B64.encode("{"), &B64.encode("null")] {
        assert_eq!(classify_settlement(true, header, &V1), Unverified);
    }
}

#[test]
fn settlement_network_ignores_case_and_whitespace() {
    let tx = format!("0x{}", "cd".repeat(32));
    for network in [" BASE ", "EIP155:8453", " eip155:8453 "] {
        let raw = json!({
            "success": true,
            "transaction": tx,
            "network": network,
            "payer": V2.payer,
            "amount": V2.amount
        });
        let header = B64.encode(raw.to_string());
        assert_eq!(
            classify_settlement(true, &header, &V2),
            SettlementEvidence::Verified { tx: tx.clone() },
            "network={network:?}"
        );
    }
    let wrong = json!({
        "success": true,
        "transaction": tx,
        "network": "BASE-SEPOLIA",
        "payer": V2.payer,
        "amount": V2.amount
    });
    assert_eq!(
        classify_settlement(true, &B64.encode(wrong.to_string()), &V2),
        SettlementEvidence::Unverified
    );
}

/// V1 402 응답 본문 샘플.
fn sample_v1_body() -> &'static str {
    r#"{
      "x402Version": 1,
      "accepts": [
        {
          "scheme": "exact",
          "network": "base-sepolia",
          "maxAmountRequired": "10000",
          "resource": "https://example.com/data",
          "description": "프리미엄 데이터",
          "payTo": "0x1111111111111111111111111111111111111111",
          "asset": "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
          "maxTimeoutSeconds": 60,
          "extra": { "name": "USDC", "version": "2" }
        }
      ]
    }"#
}

/// V2 402 응답 JSON 샘플(solana 옵션 포함).
fn sample_v2_json() -> &'static str {
    r#"{
      "x402Version": 2,
      "error": "Payment required",
      "resource": { "url": "https://www.x402.org/protected", "description": "Access to protected content", "mimeType": "" },
      "accepts": [
        { "scheme": "exact", "network": "solana:EtWTRABZaYq6iMfeYKouRu166VU2xqa1", "amount": "10000",
          "asset": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU", "payTo": "CKPKsol", "maxTimeoutSeconds": 300 },
        { "scheme": "exact", "network": "eip155:84532", "amount": "10000",
          "asset": "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
          "payTo": "0x209693Bc6afc0C5328bA36FaF03C514EF312287C", "maxTimeoutSeconds": 300,
          "extra": { "name": "USDC", "version": "2" } }
      ]
    }"#
}

fn sample_payment() -> X402Payment {
    X402Payment {
        signature: "0xabcd".into(),
        authorization: X402Authorization {
            from: "0xaaa".into(),
            to: "0xbbb".into(),
            value: "10000".into(),
            valid_after: "0".into(),
            valid_before: "9999999999".into(),
            nonce: "0x1234".into(),
        },
    }
}

fn decode(value: &str) -> Value {
    serde_json::from_slice(&B64.decode(value).unwrap()).unwrap()
}

/// 다른 EIP-712 서명 도메인을 요구하는 항목은 거부하고 도메인 이름을 오류에 포함한다.
#[test]
fn reject_requirement_asking_for_another_signing_domain() {
    let body = r#"{
      "x402Version": 2,
      "accepts": [
        { "scheme": "exact", "network": "eip155:84532", "amount": "10000",
          "asset": "0x036CbD53842c5426634e7929541eC2318f3dCF7e",
          "payTo": "0x1111111111111111111111111111111111111111",
          "extra": { "name": "GatewayWalletBatched", "version": "1",
                     "verifyingContract": "0x0077777d7eba4688bdef3e311b846f25870a19b9" } }
      ]
    }"#;
    let pr = parse_required(None, body).unwrap();
    let err = match pick_requirement(&pr) {
        Ok(_) => panic!("Gateway 도메인 요구를 골랐다 — 가드가 안 걸렸다"),
        Err(e) => e,
    };
    assert!(err.contains("GatewayWalletBatched"), "{err}");
}

/// `assetTransferMethod`가 지정된 요구는 거부하고 미지정·공백만 허용한다.
#[test]
fn non_facilitator_transfer_method_is_not_picked() {
    for method in ["some-future-scheme", "eip3009-client-broadcast"] {
        let body = format!(
            r#"{{"x402Version":2,"accepts":[
              {{"scheme":"exact","network":"base-sepolia","amount":"10000",
               "payTo":"0x1111111111111111111111111111111111111111",
               "asset":"0x036CbD53842c5426634e7929541eC2318f3dCF7e",
               "extra":{{"name":"USDC","version":"2","assetTransferMethod":"{method}"}}}}]}}"#
        );
        let pr = parse_required(None, &body).unwrap();
        let err = match pick_requirement(&pr) {
            Ok(_) => panic!("지원하지 않는 전송 방식({method})을 골랐다"),
            Err(e) => e,
        };
        assert!(err.contains(method), "{err}");
    }

    // 필드 미지정·공백은 표준 페이실리테이터 정산으로 통과한다.
    for raw in [
        r#"{"extra":{"name":"USDC"}}"#,
        r#"{"scheme":"exact"}"#,
        r#"{"extra":{"assetTransferMethod":"  "}}"#,
    ] {
        let entry: Value = serde_json::from_str(raw).unwrap();
        assert!(transfer_method_ok(&entry), "{raw}");
    }
}

/// `extra`가 없거나 활성 체인 USDC 도메인과 일치하면 통과한다.
#[test]
fn extra_absent_or_matching_still_passes() {
    let no_extra = r#"{"x402Version":1,"accepts":[
      {"scheme":"exact","network":"base-sepolia","maxAmountRequired":"1",
       "payTo":"0x1111111111111111111111111111111111111111",
       "asset":"0x036CbD53842c5426634e7929541eC2318f3dCF7e"}]}"#;
    assert!(pick_requirement(&parse_required(None, no_extra).unwrap()).is_ok());
    // verifyingContract는 대소문자를 무시하고 비교한다.
    let checksum = r#"{"x402Version":1,"accepts":[
      {"scheme":"exact","network":"base-sepolia","maxAmountRequired":"1",
       "payTo":"0x1111111111111111111111111111111111111111",
       "asset":"0x036CbD53842c5426634e7929541eC2318f3dCF7e",
       "extra":{"name":"USDC","version":"2",
                "verifyingContract":"0x036cbd53842c5426634e7929541ec2318f3dcf7e"}}]}"#;
    assert!(pick_requirement(&parse_required(None, checksum).unwrap()).is_ok());
}

/// 빈 네트워크 표기는 거부하고 활성 체인의 V1/V2 표기만 허용한다.
#[test]
fn empty_network_is_not_supported() {
    assert!(!network_supported("", &active_chain()));
    assert!(!network_supported("   ", &active_chain()));
    assert!(network_supported("base-sepolia", &active_chain()));
    assert!(network_supported("eip155:84532", &active_chain()));
}

/// V1 본문 파싱과 요구 선택을 검증한다.
#[test]
fn v1_body_parse_and_pick() {
    let pr = parse_required(None, sample_v1_body()).unwrap();
    assert_eq!(pr.version, 1);
    let req = pick_requirement(&pr).unwrap();
    assert_eq!(req.scheme, "exact");
    assert_eq!(req.amount, "10000");
    assert_eq!(req.pay_to, "0x1111111111111111111111111111111111111111");
    assert_eq!(pr.description(&req), "프리미엄 데이터");
}

/// V2 `payment-required` 헤더 파싱과 비-EVM(solana) 항목 건너뛰기를 검증한다.
#[test]
fn v2_header_parse_and_pick() {
    let header = B64.encode(sample_v2_json());
    let pr = parse_required(Some(&header), "").unwrap();
    assert_eq!(pr.version, 2);
    let req = pick_requirement(&pr).unwrap();
    assert_eq!(req.network, "eip155:84532");
    assert_eq!(req.amount, "10000");
    assert_eq!(req.pay_to, "0x209693Bc6afc0C5328bA36FaF03C514EF312287C");
    assert_eq!(pr.description(&req), "Access to protected content");
}

/// `payment-required` 헤더가 있으면 본문보다 우선한다.
#[test]
fn header_takes_precedence_over_body() {
    let header = B64.encode(sample_v2_json());
    let pr = parse_required(Some(&header), "not json").unwrap();
    assert_eq!(pr.version, 2);
}

/// 체크섬 대소문자가 섞인 `asset` 주소를 허용한다.
#[test]
fn pick_matches_checksummed_asset() {
    let pr = parse_required(None, sample_v1_body()).unwrap();
    assert!(pick_requirement(&pr).is_ok());
}

/// 활성 체인이 아닌 네트워크(base 메인넷) 요구를 거부한다.
#[test]
fn reject_unsupported_network() {
    let body = r#"{"x402Version":1,"accepts":[
      {"scheme":"exact","network":"base","maxAmountRequired":"10000",
       "payTo":"0x1","asset":"0x036cbd53842c5426634e7929541ec2318f3dcf7e"}]}"#;
    let pr = parse_required(None, body).unwrap();
    assert!(pick_requirement(&pr).is_err());
}

/// 비-EVM 네트워크만 제시된 경우 거부한다.
#[test]
fn reject_solana_only() {
    let body = r#"{"x402Version":2,"accepts":[
      {"scheme":"exact","network":"solana:Et","amount":"10000",
       "payTo":"CK","asset":"4zMMC"}]}"#;
    let pr = parse_required(None, body).unwrap();
    assert!(pick_requirement(&pr).is_err());
}

#[test]
fn settlement_reports_require_http_success() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "ab".repeat(32));
    for key in ["transaction", "txHash"] {
        for success in [true, false] {
            let raw = serde_json::json!({"success": success, (key): tx});
            let header = B64.encode(raw.to_string());
            let evidence = classify_settlement(true, &header, &V1);
            let expected = if success {
                Verified { tx: tx.clone() }
            } else {
                Failed { tx: tx.clone() }
            };
            assert_eq!(evidence, expected);
            assert_eq!(evidence.record(), Some((tx.as_str(), success)));
            assert_eq!(classify_settlement(false, &header, &V1), HttpRejected);
        }
    }
    assert_eq!(classify_settlement(false, "", &V1), HttpRejected);
    assert_eq!(HttpRejected.record(), None);
    assert_eq!(Unverified.record(), None);
}

#[test]
fn settlement_failure_keeps_only_valid_hashes() {
    for raw in [
        r#"{"success":false}"#,
        r#"{"success":false,"transaction":"0x1"}"#,
        r#"{"success":false,"txHash":42}"#,
    ] {
        let evidence = classify_settlement(true, &B64.encode(raw), &V1);
        assert_eq!(evidence, SettlementEvidence::Failed { tx: String::new() });
        assert_eq!(evidence.record(), Some(("", false)));
    }
}

/// base unit에서 USDC 십진수 문자열 변환을 검증한다.
#[test]
fn base_units_format() {
    assert_eq!(base_units_to_usdc("10000").unwrap(), "0.01");
    assert_eq!(base_units_to_usdc("1000000").unwrap(), "1");
    assert_eq!(base_units_to_usdc("1500000").unwrap(), "1.5");
    assert_eq!(base_units_to_usdc("1").unwrap(), "0.000001");
    assert_eq!(base_units_to_usdc("0").unwrap(), "0");
}

/// V1 제출 헤더(`X-PAYMENT`)와 페이로드 구조를 검증한다.
#[test]
fn submission_v1() {
    let pr = parse_required(None, sample_v1_body()).unwrap();
    let req = pick_requirement(&pr).unwrap();
    let sub = pr.build_submission(&req, &sample_payment()).unwrap();
    assert_eq!(sub.header_name, "X-PAYMENT");
    assert_eq!(sub.response_header, "X-PAYMENT-RESPONSE");
    let v = decode(&sub.value);
    assert_eq!(v["x402Version"], 1);
    assert_eq!(v["scheme"], "exact");
    assert_eq!(v["network"], "base-sepolia");
    assert_eq!(v["payload"]["authorization"]["value"], "10000");
    assert!(v.get("accepted").is_none());
}

/// V2 제출 헤더(`PAYMENT-SIGNATURE`)와 `resource`/`accepted` 원시 에코를 검증한다.
#[test]
fn submission_v2() {
    let header = B64.encode(sample_v2_json());
    let pr = parse_required(Some(&header), "").unwrap();
    let req = pick_requirement(&pr).unwrap();
    let sub = pr.build_submission(&req, &sample_payment()).unwrap();
    assert_eq!(sub.header_name, "PAYMENT-SIGNATURE");
    assert_eq!(sub.response_header, "PAYMENT-RESPONSE");
    let v = decode(&sub.value);
    assert_eq!(v["x402Version"], 2);
    assert_eq!(v["resource"]["url"], "https://www.x402.org/protected");
    assert_eq!(v["accepted"]["network"], "eip155:84532");
    assert_eq!(v["accepted"]["amount"], "10000");
    assert_eq!(v["accepted"]["extra"]["version"], "2");
    assert_eq!(v["payload"]["signature"], "0xabcd");
    assert_eq!(v["payload"]["authorization"]["value"], "10000");
}

#[test]
fn settlement_matches_signed_exact_payment() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "ab".repeat(32));
    let classify = |expect: &SettlementExpect, fields: Value| {
        let mut receipt = json!({"success":true, "transaction":tx});
        receipt
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        classify_settlement(true, &B64.encode(receipt.to_string()), expect)
    };
    assert_eq!(classify(&V1, json!({})), Verified { tx: tx.clone() });
    assert_eq!(classify(&V2, json!({})), Unverified);
    for (chain_id, short, caip, wrong) in [
        (8453, "base", "eip155:8453", "eip155:84532"),
        (84532, "base-sepolia", "eip155:84532", "base"),
    ] {
        for protocol_version in [1, 2] {
            let expect = SettlementExpect {
                protocol_version,
                chain_id,
                ..V1
            };
            for network in [short, caip] {
                let fields = json!({"network":network, "payer":V1.payer.to_ascii_lowercase(), "amount":"10000"});
                assert_eq!(classify(&expect, fields), Verified { tx: tx.clone() });
            }
            for fields in [
                json!({"network":wrong}),
                json!({"network":null}),
                json!({"network":chain_id}),
                json!({"network":""}),
                json!({"network":caip, "payer":"0xdead"}),
                json!({"network":caip, "payer":null}),
                json!({"network":caip, "amount":"10001"}),
                json!({"network":caip, "amount":"0.01"}),
                json!({"network":caip, "amount":10000}),
                json!({"network":caip, "amount":null}),
                json!({"network":wrong, "success":false}),
            ] {
                assert_eq!(classify(&expect, fields.clone()), Unverified, "{fields}");
            }
        }
    }
}

#[test]
fn pending_requires_matching_payment_even_on_http_errors() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "aB".repeat(32));
    for http_ok in [true, false] {
        let classify = |raw: Value| classify_settlement(http_ok, &B64.encode(raw.to_string()), &V2);
        for key in ["transaction", "txHash"] {
            for success in [true, false] {
                let evidence = classify(json!({
                    "success":success, "errorReason":"settlement_pending", (key):tx,
                    "network":"eip155:8453", "payer":V2.payer, "amount":V2.amount
                }));
                assert_eq!(evidence, Pending { tx: tx.clone() });
                assert_eq!(evidence.record(), None);
            }
        }
        for mut raw in [
            json!({"network":"base"}),
            json!({"network":"base","transaction":"0x1"}),
        ] {
            raw["errorReason"] = json!("settlement_pending");
            assert_eq!(classify(raw), Pending { tx: String::new() });
        }
        for mut raw in [
            json!({"transaction":tx}),
            json!({"network":null,"transaction":tx}),
            json!({"network":"base-sepolia","transaction":tx}),
            json!({"network":"base","transaction":tx,"payer":"0xdead"}),
            json!({"network":"base","transaction":tx,"amount":"9"}),
        ] {
            raw["errorReason"] = json!("settlement_pending");
            assert_eq!(classify(raw), Unverified);
        }
        let v1 = json!({"errorReason":"settlement_pending","transaction":tx});
        assert_eq!(
            classify_settlement(http_ok, &B64.encode(v1.to_string()), &V1),
            Pending { tx: tx.clone() }
        );
        let other = classify(json!({
            "success":false, "transaction":tx, "network":"base", "errorReason":"SETTLEMENT_PENDING"
        }));
        assert_eq!(
            other,
            if http_ok {
                Failed { tx: tx.clone() }
            } else {
                HttpRejected
            }
        );
        for raw in ["%%%", &B64.encode("{")] {
            assert_eq!(
                classify_settlement(http_ok, raw, &V2),
                if http_ok { Unverified } else { HttpRejected }
            );
        }
    }
}
