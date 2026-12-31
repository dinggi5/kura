use super::*;
use crate::policy::worker::{NotifyPolicy, WorkerTrigger};
use crate::policy::{BASE_MAINNET_ID, BASE_SEPOLIA_ID};

fn rule(target: WorkerTarget, chain_id: u64) -> WorkerRule {
    WorkerRule {
        id: "r".into(),
        name: "r".into(),
        enabled: true,
        chain_id,
        trigger: WorkerTrigger::Manual,
        target,
        max_price_usdc: "0.01".into(),
        notify: NotifyPolicy::Always,
        memo: String::new(),
        created_at: 0,
        updated_at: 0,
    }
}

fn service(id: &str, method: Option<WorkerHttpMethod>) -> WorkerTarget {
    WorkerTarget::Service {
        service_id: id.into(),
        method,
        body: None,
    }
}

#[test]
fn url_targets_are_revalidated() {
    let dir = crate::agent::tests::temp_dir("worker-url");
    let ok = rule(
        WorkerTarget::Url {
            url: "https://API.example.com?q=1".into(),
            method: WorkerHttpMethod::Post,
            body: Some(serde_json::json!({"a": 1})),
        },
        BASE_SEPOLIA_ID,
    );
    let t = resolve_rule_target(&dir, &ok).unwrap();
    assert_eq!(t.url, "https://api.example.com/?q=1");
    assert_eq!(t.request.method, reqwest::Method::POST);
    assert!(t.request.body.is_some());
    for bad in ["http://api.example.com/x", "https://127.0.0.1/x", "https://localhost/x"] {
        let r = rule(
            WorkerTarget::Url {
                url: bad.into(),
                method: WorkerHttpMethod::Get,
                body: None,
            },
            BASE_SEPOLIA_ID,
        );
        assert!(resolve_rule_target(&dir, &r).is_err(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn service_targets_fail_closed() {
    let dir = crate::agent::tests::temp_dir("worker-svc");
    let builtin = resolve_rule_target(&dir, &rule(service("exa-search", None), BASE_MAINNET_ID));
    assert_eq!(builtin.unwrap().request.method, reqwest::Method::POST);
    let get = resolve_rule_target(
        &dir,
        &rule(service("exa-search", Some(WorkerHttpMethod::Get)), BASE_MAINNET_ID),
    );
    assert_eq!(get.unwrap().request.method, reqwest::Method::GET);
    assert!(
        resolve_rule_target(&dir, &rule(service("exa-search", None), BASE_SEPOLIA_ID)).is_err(),
        "다른 네트워크 서비스"
    );
    assert!(resolve_rule_target(&dir, &rule(service("nope", None), BASE_MAINNET_ID)).is_err());
    std::fs::write(dir.join(crate::policy::CUSTOM_SERVICES_FILE), b"{broken").unwrap();
    assert!(
        resolve_rule_target(&dir, &rule(service("custom-a", None), BASE_MAINNET_ID)).is_err()
    );
    assert!(
        resolve_rule_target(&dir, &rule(service("exa-search", None), BASE_MAINNET_ID)).is_ok(),
        "내장 서비스는 사용자 목록 손상과 무관하다"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn production_options_force_worker_key_and_public_https() {
    let r = rule(service("exa-search", None), BASE_MAINNET_ID);
    let o = worker_options(&r, true, false).unwrap();
    assert!(o.require_public_https && o.headless_auto_only && !o.fresh);
    assert_eq!(o.max_price_micro_usdc, Some(10_000));
    assert_eq!(o.agent_id_override.as_deref(), Some(crate::policy::WORKER_AGENT_ID));
    let mut bad = r;
    bad.max_price_usdc = "0".into();
    assert!(worker_options(&bad, true, false).is_err());
}

#[test]
fn outcome_mapping_distinguishes_decline_and_incomplete_paid_body() {
    use crate::fetch::FetchedBody;
    use crate::flow::{X402Outcome, X402Result};
    use crate::policy::worker::{
        WorkerRunStatus, HEADLESS_BLOCKED_PREFIX, HEADLESS_PAUSED_LOCKED_PREFIX,
    };
    use crate::x402::SettlementEvidence;

    let wrap = |outcome| {
        Ok(X402Result {
            outcome,
            agent: None,
            agent_note: String::new(),
        })
    };
    let (s, _, _) = exec::map_outcome_for_test(wrap(X402Outcome::Declined {
        status: "failed".into(),
        detail: format!("{HEADLESS_PAUSED_LOCKED_PREFIX}: locked"),
    }));
    assert_eq!(s, WorkerRunStatus::PausedLocked);

    let (s, _, _) = exec::map_outcome_for_test(wrap(X402Outcome::Declined {
        status: "failed".into(),
        detail: format!("{HEADLESS_BLOCKED_PREFIX}: limit"),
    }));
    assert_eq!(s, WorkerRunStatus::Blocked);

    let (s, _, _) = exec::map_outcome_for_test(wrap(X402Outcome::Declined {
        status: "rejected".into(),
        detail: "user rejected".into(),
    }));
    assert_eq!(s, WorkerRunStatus::Blocked);

    let (s, _, detail) = exec::map_outcome_for_test(wrap(X402Outcome::Declined {
        status: "failed".into(),
        detail: "timed out before signing".into(),
    }));
    assert_eq!(s, WorkerRunStatus::Error);
    assert_eq!(detail, "timed out before signing");

    // 본문이 숨겨졌거나(notice 존재) 불완전하면 body_sha256 을 비우고 경고를 detail 로 보존한다.
    let (s, sha, detail) = exec::map_outcome_for_test(wrap(X402Outcome::Paid {
        notice: "withheld".into(),
        http_status: 200,
        evidence: SettlementEvidence::Verified {
            tx: "0x11".into(),
        },
        amount: "0.01".into(),
        pay_to: "0x22".into(),
        resource: "https://api.example.com/a".into(),
        settlement: String::new(),
        settlement_tx: "0x11".into(),
        settlement_explorer: String::new(),
        body: FetchedBody::default(),
    }));
    assert_eq!(s, WorkerRunStatus::Ok);
    assert!(sha.is_none());
    assert_eq!(detail, "withheld");
}
