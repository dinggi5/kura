// ERC-8004 URI 파싱·도메인/지갑 대조·revert 판별 단위 테스트.

use base64::{engine::general_purpose::STANDARD as B64, Engine};

use super::parse::MAX_NAME_CHARS;
use super::rpc::is_revert;
use super::*;

#[test]
fn host_of_reads_the_host_only() {
    assert_eq!(
        host_of("https://api.example.com/x/y?z=1").as_deref(),
        Some("api.example.com")
    );
    assert_eq!(host_of("http://Example.COM").as_deref(), Some("example.com"));
    assert_eq!(
        host_of("https://www.example.com/").as_deref(),
        Some("example.com")
    );
    assert_eq!(
        host_of("https://example.com:8443/p").as_deref(),
        Some("example.com")
    );
    assert_eq!(
        host_of("https://user:pw@example.com/p").as_deref(),
        Some("example.com")
    );
    assert_eq!(
        host_of("https://example.com./").as_deref(),
        Some("example.com")
    ); // 루트 점 제거
    assert_eq!(host_of("https://[::1]:8545/").as_deref(), Some("[::1]"));
}

/// 스킴이 없거나 공백이 섞인 비정상 URL을 거부한다.
#[test]
fn host_of_rejects_non_urls() {
    assert_eq!(host_of("example.com"), None);
    assert_eq!(host_of(""), None);
    assert_eq!(host_of("https://"), None);
    assert_eq!(host_of("https:// spaced.com"), None);
}

/// `http(s)`·`ipfs:`·빈 `tokenURI`에서는 저장소 호스트를 서비스 도메인으로 채택하지 않는다.
#[test]
fn https_token_uri_yields_no_claimed_domain() {
    assert!(
        domains_from_token_uri("https://marketplace.olas.network/erc8004/base/ai-agents/5")
            .is_empty()
    );
    assert!(domains_from_token_uri("ipfs://bafy…").is_empty());
    assert!(domains_from_token_uri("").is_empty());
}

/// `data:` base64 등록 JSON에서 `web` 우선으로 서비스 도메인과 이름을 추출한다.
#[test]
fn domain_from_data_uri_registration() {
    let json = r#"{"name":"ClawNews","services":[
        {"name":"OASF","endpoint":"https://github.com/agntcy/oasf/"},
        {"name":"web","endpoint":"https://clawnews.io"}]}"#;
    let uri = format!("data:application/json;base64,{}", B64.encode(json));
    assert_eq!(
        domains_from_token_uri(&uri),
        vec!["clawnews.io", "github.com"]
    );
    assert_eq!(name_from_token_uri(&uri).as_deref(), Some("ClawNews"));
}

/// `web` 항목이 없을 때 http(s) 엔드포인트만 추출하고 비-HTTP 스킴은 제외한다.
#[test]
fn domains_skip_non_http_endpoints() {
    let json = r#"{"services":[{"name":"a2a","endpoint":"ipfs://x"},
        {"name":"mcp","endpoint":"https://mcp.example.com/sse"}]}"#;
    let uri = format!("data:application/json;base64,{}", B64.encode(json));
    assert_eq!(domains_from_token_uri(&uri), vec!["mcp.example.com"]);
}

/// `web` 외 등록된 엔드포인트 호스트도 일치로 인정하고 미등록 호스트는 불일치로 판정한다.
#[test]
fn trust_matches_any_registered_endpoint() {
    let json = r#"{"services":[{"name":"web","endpoint":"https://example.com"},
        {"name":"x402","endpoint":"https://api.example.com/pay"}]}"#;
    let uri = format!("data:application/json;base64,{}", B64.encode(json));
    let domains = domains_from_token_uri(&uri);
    assert_eq!(domains, vec!["example.com", "api.example.com"]);

    let mut r = rec("0x1", "example.com");
    r.service_domains = domains;
    assert_eq!(
        trust_from(&r, "0x1", "https://api.example.com/pay/9").domain_check,
        "match"
    );
    assert_eq!(
        trust_from(&r, "0x1", "https://evil.example/pay").domain_check,
        "differs"
    );
}

/// 요청 URL이 없는 직접 송금은 도메인 대조를 `unknown`으로 두고 지갑 주소만 대조한다.
#[test]
fn transfer_has_no_domain_anchor() {
    let r = rec("0xAbC", "api.example.com");
    let t = trust_from(&r, "0xabc", "");
    assert_eq!(t.wallet_check, "match");
    assert_eq!(
        t.domain_check, "unknown",
        "대조할 URL 이 없으면 모름이어야 한다"
    );
    assert!(t.resource_domain.is_empty());

    let t = trust_from(&r, "0xdeadbeef", "");
    assert_eq!(t.wallet_check, "differs");
    assert_eq!(t.domain_check, "unknown");
}

/// 손상된 `data:` URI나 `services` 누락은 빈 도메인 목록으로 처리한다.
#[test]
fn broken_data_uri_is_unknown() {
    assert!(domains_from_token_uri("data:application/json;base64,!!!!").is_empty());
    assert!(domains_from_token_uri("data:text/plain,hello").is_empty());
    let uri = format!("data:application/json;base64,{}", B64.encode("{\"name\":\"x\"}"));
    assert!(domains_from_token_uri(&uri).is_empty());
    assert_eq!(name_from_token_uri(&uri).as_deref(), Some("x"));
}

/// 퍼센트 인코딩된 비-base64 `data:` URI를 디코딩해 도메인과 이름을 추출한다.
#[test]
fn percent_encoded_data_uri_is_decoded() {
    let json = r#"{"name":"a b","services":[{"name":"web","endpoint":"https://api.example.com/x"}]}"#;
    let encoded: String = json
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '~' | '/' | ':' => c.to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect();
    let uri = format!("data:application/json,{encoded}");
    assert_eq!(domains_from_token_uri(&uri), vec!["api.example.com"]);
    assert_eq!(name_from_token_uri(&uri).as_deref(), Some("a b"));
}

/// `percent_decode`는 `+`를 유지하고 잘못된 `%` 시퀀스를 원문 그대로 남긴다.
#[test]
fn percent_decode_does_not_invent_characters() {
    let uri = r#"data:application/json,{"name":"a+b"}"#;
    assert_eq!(name_from_token_uri(uri).as_deref(), Some("a+b"));
    let uri = r#"data:application/json,{"name":"100%"}"#;
    assert_eq!(name_from_token_uri(uri).as_deref(), Some("100%"));
    let uri = r##"data:application/json,{"name":"%zz"}"##;
    assert_eq!(name_from_token_uri(uri).as_deref(), Some("%zz"));
}

/// `declared_name`은 제어문자를 제거하고 `MAX_NAME_CHARS`로 절단한다.
#[test]
fn declared_name_is_sanitized() {
    let json = serde_json::json!({ "name": format!("A\nB{}", "x".repeat(300)) }).to_string();
    let uri = format!("data:application/json;base64,{}", B64.encode(&json));
    let name = name_from_token_uri(&uri).expect("이름");
    assert!(!name.contains('\n'));
    assert_eq!(name.chars().count(), MAX_NAME_CHARS);
}

fn rec(wallet: &str, domain: &str) -> AgentRecord {
    AgentRecord {
        agent_id: 123,
        chain_id: 8453,
        registered: true,
        owner: "0xowner".into(),
        wallet: wallet.into(),
        token_uri: String::new(),
        uri_domain: domain.into(),
        service_domains: if domain.is_empty() {
            Vec::new()
        } else {
            vec![domain.to_string()]
        },
        declared_name: String::new(),
        feedback_clients: Some(7),
    }
}

/// 지갑 주소와 리소스 도메인이 모두 일치하는 경우를 검증한다.
#[test]
fn trust_marks_match() {
    let t = trust_from(
        &rec("0xAbC0000000000000000000000000000000000001", "api.example.com"),
        "0xabc0000000000000000000000000000000000001",
        "https://api.example.com/paid/thing",
    );
    assert_eq!(t.wallet_check, "match");
    assert_eq!(t.domain_check, "match");
    assert_eq!(t.resource_domain, "api.example.com");
    assert_eq!(t.feedback_clients, Some(7));
}

/// 수취 주소가 등록 지갑과 다르면 `wallet_check = differs`를 반환한다.
#[test]
fn trust_marks_wallet_swap() {
    let t = trust_from(
        &rec("0x1111111111111111111111111111111111111111", "api.example.com"),
        "0x2222222222222222222222222222222222222222",
        "https://api.example.com/x",
    );
    assert_eq!(t.wallet_check, "differs");
    assert_eq!(t.domain_check, "match");
}

/// 리소스 도메인이 등록 도메인과 다르면 `domain_check = differs`를 반환한다.
#[test]
fn trust_marks_domain_mismatch() {
    let t = trust_from(
        &rec("0x1111111111111111111111111111111111111111", "other.example"),
        "0x1111111111111111111111111111111111111111",
        "https://api.example.com/x",
    );
    assert_eq!(t.wallet_check, "match");
    assert_eq!(t.domain_check, "differs");
}

/// 지갑 미설정 또는 리소스 URL 부재 시 불일치가 아니라 `unset`/`unknown`을 반환한다.
#[test]
fn missing_values_are_unknown_not_differs() {
    let t = trust_from(&rec("", ""), "0x1", "https://api.example.com/x");
    assert_eq!(t.wallet_check, "unset");
    assert_eq!(t.domain_check, "unknown");

    let t2 = trust_from(&rec("0x1", "api.example.com"), "0x1", "");
    assert_eq!(t2.domain_check, "unknown");
}

/// 미등록 에이전트는 지갑·도메인 대조 모두 `unknown`을 반환한다.
#[test]
fn unregistered_agent_has_no_comparisons() {
    let mut r = rec("", "");
    r.registered = false;
    let t = trust_from(&r, "0x1", "https://x.example/y");
    assert!(!t.registered);
    assert_eq!(t.wallet_check, "unknown");
    assert_eq!(t.domain_check, "unknown");
}

/// 네트워크 실조회 테스트(`KURA_CHAIN_ID=8453 cargo test -p kura-mcp -- --ignored --nocapture`).
#[tokio::test]
#[ignore = "네트워크 필요 — Base 메인넷 레지스트리 실조회"]
async fn live_lookup_base_mainnet_agent_one() {
    let rec = lookup(1).await.expect("조회");
    assert!(rec.registered);
    assert_eq!(rec.chain_id, 8453, "KURA_CHAIN_ID=8453 로 실행할 것");
    assert!(rec.token_uri.starts_with("data:"), "{}", rec.token_uri);
    assert_eq!(rec.uri_domain, "clawnews.io");
    assert!(rec.service_domains.contains(&"clawnews.io".to_string()));
    assert_eq!(rec.declared_name, "ClawNews");
    assert!(!rec.wallet.is_empty());
    assert!(rec.feedback_clients.unwrap_or(0) > 0);

    let ok = trust_from(&rec, &rec.wallet, "https://clawnews.io/paid");
    assert_eq!(ok.wallet_check, "match");
    assert_eq!(ok.domain_check, "match");
    let swapped = trust_from(
        &rec,
        "0x000000000000000000000000000000000000dEaD",
        "https://evil.example/paid",
    );
    assert_eq!(swapped.wallet_check, "differs");
    assert_eq!(swapped.domain_check, "differs");
}

/// 미등록 에이전트 번호는 에러가 아니라 `registered = false`를 반환한다.
#[tokio::test]
#[ignore = "네트워크 필요 — Base 메인넷 레지스트리 실조회"]
async fn live_lookup_missing_agent_is_not_an_error() {
    let rec = lookup(999_999_999).await.expect("조회는 성공해야 한다");
    assert!(!rec.registered);
    assert!(rec.wallet.is_empty());
}

/// 컨트랙트 revert와 네트워크·레이트리밋 오류를 구분한다.
#[test]
fn revert_is_distinguished_from_network_failure() {
    assert!(is_revert(
        "server returned an error response: execution reverted"
    ));
    assert!(is_revert("Execution Reverted"));
    assert!(!is_revert("over rate limit"));
    assert!(!is_revert("error sending request for url"));
    assert!(!is_revert("connection closed before message completed"));
}
