use super::{expected_payment, seller_settlement_link, x402, SettlementEvidence};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::json;

fn reports() -> Vec<(String, bool)> {
    let mut cases = vec![
        (String::new(), false),
        ("%%%".into(), false),
        (B64.encode("{"), false),
        (B64.encode(r#"{"settled":true}"#), false),
        (
            B64.encode(json!({"txHash": format!("0x{}", "aa".repeat(32))}).to_string()),
            false,
        ),
        (
            B64.encode(r#"{"success":false,"network":"eip155:84532"}"#),
            true,
        ),
    ];
    // 66바이트라도 두 번째 바이트가 문자 경계가 아닐 수 있다.
    for tx in [
        format!("한{}", "a".repeat(63)),
        format!("0x{}한", "a".repeat(61)),
        format!("0x{}", "a".repeat(63)),
        format!("0x{}", "a".repeat(65)),
        format!("0x{}z", "a".repeat(63)),
    ] {
        for failed in [false, true] {
            let raw = json!({"success": !failed, "transaction": tx, "network":"eip155:84532"});
            cases.push((B64.encode(raw.to_string()), failed));
        }
    }
    cases
}

#[test]
fn unusable_hash_preserves_only_explicit_failure() {
    for (report, failed) in reports() {
        let evidence = x402::classify_settlement(true, &report, &expected_payment("10000"));
        let expected = if failed {
            SettlementEvidence::Failed { tx: String::new() }
        } else {
            SettlementEvidence::Unverified
        };
        assert_eq!(evidence, expected);
        assert_eq!(
            seller_settlement_link(&evidence, "https://basescan.org/tx/"),
            (String::new(), String::new())
        );
    }
}

#[test]
fn unrelated_pending_report_keeps_content_without_a_transaction_link() {
    use crate::i18n::Lang;
    let expect = expected_payment("10000");
    for mut receipt in [
        json!({}),
        json!({"network":"base"}),
        json!({"network":"base-sepolia","payer":"0xdead"}),
        json!({"network":"base-sepolia","amount":"10001"}),
    ] {
        receipt["errorReason"] = json!("settlement_pending");
        receipt["transaction"] = json!(format!("0x{}", "ab".repeat(32)));
        let raw = B64.encode(receipt.to_string());
        let evidence = x402::classify_settlement(false, &raw, &expect);
        assert_eq!(evidence.record(), None);
        let (settlement_tx, settlement_explorer) =
            seller_settlement_link(&evidence, "https://sepolia.basescan.org/tx/");
        let out = super::X402Outcome::Paid {
            http_status: 402,
            evidence,
            notice: String::new(),
            amount: "0.01".into(),
            pay_to: "0xabc".into(),
            resource: "https://example.com".into(),
            settlement: raw,
            settlement_tx,
            settlement_explorer,
            body: super::FetchedBody::text("content"),
        };
        let result = out.to_json();
        assert_eq!(result["status"], "settlement_unverified");
        assert_eq!(result["payment"], "unknown");
        assert_eq!(result["body"], "content");
        assert_eq!(result["settlement_tx"], "");
        assert_eq!(result["settlement_explorer"], "");
        assert!(out.notice(Lang::En).contains("Do not pay again"));
        assert!(out.notice(Lang::Ko).contains("다시 결제하지 말고"));
    }
}

#[test]
fn matching_receipts_link_to_the_paid_chain() {
    use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
    let tx = format!("0x{}", "ab".repeat(32));
    for chain in [BASE_MAINNET, BASE_SEPOLIA] {
        for (protocol_version, network) in [
            (1, None),
            (1, Some(chain.x402_network_v1)),
            (2, Some(chain.x402_network_caip2)),
        ] {
            let expect = x402::SettlementExpect {
                protocol_version,
                chain_id: chain.chain_id,
                ..expected_payment("10000")
            };
            let mut receipt = json!({"success": true, "transaction": tx});
            if let Some(network) = network {
                receipt["network"] = json!(network);
            }
            let evidence =
                x402::classify_settlement(true, &B64.encode(receipt.to_string()), &expect);
            assert_eq!(evidence, SettlementEvidence::Verified { tx: tx.clone() });
            assert_eq!(evidence.record(), Some((tx.as_str(), true)));
            assert_eq!(
                seller_settlement_link(&evidence, chain.explorer_tx_prefix),
                (tx.clone(), format!("{}{tx}", chain.explorer_tx_prefix))
            );
        }
    }
}

#[cfg(unix)]
mod isolated {
    use super::super::contract::{challenge, Contract};
    use super::super::resilience::{isolated_home, read_entries, run_approved, settlements};
    use super::super::*;
    use super::reports;
    use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
    use serde_json::json;
    use std::fs;
    use std::sync::Barrier;
    use std::time::Duration;

    #[tokio::test]
    async fn http_success_distinguishes_failed_missing_and_malformed_settlement() {
        let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
            return;
        };
        let cases = reports();
        let (base, rx) = spawn_mock(
            cases
                .iter()
                .map(|(report, _)| {
                    let header = if report.is_empty() {
                        String::new()
                    } else {
                        format!("PAYMENT-RESPONSE: {report}\r\n")
                    };
                    http("200 OK", &header, "{}")
                })
                .collect(),
        );
        let path = settlements(&dir, BASE_SEPOLIA);
        let mut expected = Vec::new();
        for (i, (report, failed)) in cases.into_iter().enumerate() {
            let nonce = format!("0x{i:064x}");
            let out = deliver(Delivery {
                dir: None,
                sub: submission(),
                url: &base,
                request: &sample_request(),
                payment_nonce: Some(&nonce),
                expect: expected_payment("10000"),
                root_owner: None,
                explorer_prefix: BASE_SEPOLIA.explorer_tx_prefix,
                amount: "0.01".into(),
                pay_to: "0xabc".into(),
                resource: base.clone(),
                opts: &crate::flow::X402Options::default(),
            })
            .await
            .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .header("payment-signature"),
                Some("c2lnbmVk")
            );
            let result = out.to_json();
            assert_eq!(result["http_status"], 200);
            assert_eq!(result["settlement"], report);
            assert_eq!(result["settlement_tx"], "");
            assert_eq!(result["settlement_explorer"], "");
            assert_eq!(result["tx"], "");
            assert!(out.paid());
            if failed {
                assert_eq!(out.payment_state(), PAYMENT_UNKNOWN);
                assert_eq!(result["status"], "settlement_failed");
                expected.push(json!({"nonce": nonce, "tx": "", "success": false, "authorizer": expected_payment("10000").payer}));
            } else {
                assert_eq!(out.payment_state(), PAYMENT_UNKNOWN);
                assert_eq!(result["status"], "settlement_unverified");
                assert_eq!(result["body"], "{}");
                assert_eq!(result["content_type"], "application/json");
                assert!(result["notice"]
                    .as_str()
                    .unwrap()
                    .contains("Do not pay again"));
            }
            if expected.is_empty() {
                assert!(!path.exists());
            } else {
                assert_eq!(read_entries(&path), expected);
            }
        }
    }

    #[tokio::test]
    async fn only_http_success_records_an_explicit_failure() {
        use super::{Engine, B64};
        let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
            return;
        };
        let tx = format!("0x{}", "ab".repeat(32));
        let path = settlements(&dir, BASE_SEPOLIA);
        for (status, success) in [
            ("402 Payment Required", true),
            ("500 Error", false),
            ("200 OK", false),
        ] {
            let raw = json!({"success": success, "transaction": tx, "network":"eip155:84532"});
            let header = format!("PAYMENT-RESPONSE: {}\r\n", B64.encode(raw.to_string()));
            let (url, _rx) = spawn_mock(vec![http(status, &header, "{}")]);
            let nonce = format!("0x{:064x}", 1);
            let out = deliver(Delivery {
                dir: None,
                sub: submission(),
                url: &url,
                request: &sample_request(),
                payment_nonce: Some(&nonce),
                expect: expected_payment("10000"),
                root_owner: None,
                explorer_prefix: BASE_SEPOLIA.explorer_tx_prefix,
                amount: "0.01".into(),
                pay_to: "0xabc".into(),
                resource: url.clone(),
                opts: &crate::flow::X402Options::default(),
            })
            .await
            .unwrap();
            let result = out.to_json();
            assert_eq!(result["payment"], "unknown");
            assert_eq!(result["status"], "settlement_failed");
            assert_eq!(result["settlement_tx"], "");
            assert_eq!(result["settlement_explorer"], "");
            if status.starts_with("200") {
                assert_eq!(
                    read_entries(&path),
                    [
                        json!({"nonce": nonce, "tx": tx, "success": false, "authorizer": expected_payment("10000").payer})
                    ]
                );
            } else {
                assert!(!path.exists());
            }
        }
    }

    #[tokio::test]
    async fn mismatched_and_pending_receipts_leave_signed_history_untouched() {
        use super::{Engine, B64};
        let Some(dir) = isolated_home(&[BASE_MAINNET]) else {
            return;
        };
        let tx = format!("0x{}", "ab".repeat(32));
        for (status, reported_pending, fields, expect_pending) in [
            ("200 OK", false, json!({"network":"eip155:84532"}), false),
            ("200 OK", false, json!({}), false),
            (
                "200 OK",
                false,
                json!({"network":"base","payer":"0xdead"}),
                false,
            ),
            (
                "200 OK",
                false,
                json!({"network":"base","amount":"1234568"}),
                false,
            ),
            ("200 OK", true, json!({"network":"eip155:8453"}), true),
            ("200 OK", true, json!({}), false),
            (
                "200 OK",
                true,
                json!({"network":"base","payer":"0xdead"}),
                false,
            ),
            (
                "200 OK",
                true,
                json!({"network":"base","amount":"1234568"}),
                false,
            ),
            (
                "402 Payment Required",
                true,
                json!({"network":"eip155:8453"}),
                true,
            ),
            (
                "502 Bad Gateway",
                true,
                json!({"network":"base-sepolia"}),
                false,
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/paid", listener.local_addr().unwrap());
            let case = Contract::new(BASE_MAINNET, 2, &url);
            let mut receipt = fields;
            receipt["transaction"] = json!(tx);
            receipt["success"] = json!(!reported_pending);
            if reported_pending {
                receipt["errorReason"] = json!("settlement_pending");
                let fields = receipt.as_object_mut().unwrap();
                let auth = &case.payload["authorization"];
                fields
                    .entry("payer")
                    .or_insert_with(|| auth["from"].clone());
                fields
                    .entry("amount")
                    .or_insert_with(|| auth["value"].clone());
            }
            let raw = B64.encode(receipt.to_string());
            let response = http(status, &format!("PAYMENT-RESPONSE: {raw}\r\n"), "content");
            let _rx = serve_mock(
                listener.try_clone().unwrap(),
                vec![challenge(&case.required), response],
            );
            let out = run_approved(&dir, &case, &url, &FetchRequest::get())
                .await
                .unwrap()
                .outcome;
            let result = out.to_json();
            assert_eq!(result["payment"], "unknown");
            assert_eq!(result["paid"], true);
            assert_eq!(
                result["status"],
                if expect_pending {
                    "settlement_pending"
                } else {
                    "settlement_unverified"
                }
            );
            assert_eq!(result["settlement"], raw);
            assert_eq!(
                result["settlement_tx"],
                if expect_pending { tx.as_str() } else { "" }
            );
            assert_eq!(
                result["settlement_explorer"],
                if expect_pending {
                    format!("https://basescan.org/tx/{tx}")
                } else {
                    String::new()
                }
            );
            assert_eq!(result["body"], "content");
            assert_eq!(result["content_type"], "application/json");
            let notice = result["notice"].as_str().unwrap();
            assert!(notice.contains("Do not pay again"));
            assert_eq!(notice.contains("settlement is pending"), expect_pending);
            assert_eq!(notice.contains("could not be verified"), !expect_pending);
            assert!(!settlements(&dir, BASE_MAINNET).exists());
            assert!(!settlements(&dir, BASE_SEPOLIA).exists());
            assert_no_retry(&listener);
        }
    }

    #[test]
    fn concurrent_writers_preserve_prior_entries_and_replays() {
        let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
            return;
        };
        let chain = BASE_MAINNET.chain_id;
        let path = settlements(&dir, BASE_MAINNET);
        let prior = json!({"nonce": "prior", "tx": "", "success": false});
        fs::write(&path, json!([prior]).to_string()).unwrap();
        // 교체 전에 중단된 쓰기의 임시 파일은 복구 대상이 아니다.
        fs::write(dir.join(".x402_settlements-8453.json.0.0.tmp"), b"[{").unwrap();
        let barrier = Barrier::new(8);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let start = &barrier;
                scope.spawn(move || {
                    let nonce = format!("0x{i:064x}");
                    let tx = format!("0x{:064x}", i + 100);
                    start.wait();
                    for _ in 0..2 {
                        payment::record_settlement(chain, &nonce, &tx, true).unwrap();
                    }
                });
            }
        });
        let entries = read_entries(&path);
        assert_eq!(entries[0], prior);
        assert_eq!(entries.len(), 17);
        for i in 0..8 {
            let expected = json!({"nonce": format!("0x{i:064x}"), "tx": format!("0x{:064x}", i + 100), "success": true});
            assert_eq!(entries.iter().filter(|e| **e == expected).count(), 2);
        }
        assert!(!settlements(&dir, BASE_SEPOLIA).exists());
    }

    #[test]
    fn interrupted_settlement_file_is_quarantined_before_recovery() {
        let Some(dir) = isolated_home(&[BASE_SEPOLIA]) else {
            return;
        };
        let path = settlements(&dir, BASE_SEPOLIA);
        let broken = br#"[{"nonce":"prior","tx":"","success":false},{"nonce":"cut"#;
        fs::write(&path, broken).unwrap();
        for nonce in ["next", "last"] {
            payment::record_settlement(BASE_SEPOLIA.chain_id, nonce, "", false).unwrap();
        }
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("x402_settlements.json.broken.")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(&backups[0]).unwrap(), broken);
        assert_eq!(
            read_entries(&path),
            ["next", "last"].map(|nonce| json!({"nonce": nonce, "tx": "", "success": false}))
        );
    }
}
