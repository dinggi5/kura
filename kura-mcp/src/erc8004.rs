// ERC-8004(Trustless Agents) 읽기 전용 온체인 조회.
//
// IdentityRegistry v2는 주소 → 에이전트 역조회와 인덱싱된 이벤트를 제공하지 않으므로,
// 호출자가 전달한 agent_id의 온체인 기록을 읽어 실제 수취 주소·결제 URL 도메인과 대조한다.
// - 온체인 읽기만 수행한다(http(s) tokenURI는 웹 요청하지 않고 data: URI만 파싱).
// - 안전 판정 없이 일치/불일치/모름 사실만 반환한다(등록·피드백은 무허가).
// - 자기신고 이름(`declared_name`)은 사칭 방지를 위해 승인 창에 쓰지 않고 MCP 결과에만 포함한다.

use alloy::primitives::{Address, U256};
use alloy::providers::ProviderBuilder;
use alloy::sol;
use base64::{
    engine::general_purpose::{STANDARD as B64, STANDARD_NO_PAD as B64_NP},
    Engine,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::chain::active_chain;
use crate::policy;
use crate::wallet::{effective_rpc, jigap_dir, redact_urls};
use crate::{tf, ts};

/// 외부 온체인 입력(tokenURI·등록 JSON)의 바이트 상한.
const MAX_URI_BYTES: usize = 64 * 1024;

/// 표시용 `declared_name` 문자 수 상한(MCP 결과 전용).
const MAX_NAME_CHARS: usize = 120;

/// 대조할 서비스 호스트 개수 상한.
const MAX_SERVICE_DOMAINS: usize = 16;

/// 조회 전체 타임아웃. 결제 경로 앞단의 선택 기능이므로 느린 RPC가 결제를 막지 않게 상한을 둔다.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

sol! {
    #[sol(rpc)]
    interface IIdentityRegistry {
        function ownerOf(uint256 tokenId) external view returns (address);
        function tokenURI(uint256 tokenId) external view returns (string);
        function getAgentWallet(uint256 agentId) external view returns (address);
    }

    #[sol(rpc)]
    interface IReputationRegistry {
        function getClients(uint256 agentId) external view returns (address[]);
    }
}

/// 레지스트리에서 읽은 에이전트 기록(안전 판정 없음).
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct AgentRecord {
    pub agent_id: u64,
    pub chain_id: u64,
    /// 온체인 등록 여부(`ownerOf` 성공).
    pub registered: bool,
    /// NFT 소유자 주소(미등록 시 빈 문자열).
    pub owner: String,
    /// 등록 지갑(`agentWallet`). 미설정(0x0)·미등록 시 빈 문자열.
    pub wallet: String,
    /// `tokenURI` 원문(웹 요청하지 않음).
    pub token_uri: String,
    /// 대표 표시 도메인(`service_domains` 첫 항목, 없으면 빈 문자열).
    pub uri_domain: String,
    /// 등록 JSON이 명시한 서비스 호스트 목록(주장값).
    /// web·mcp·x402 엔드포인트 호스트가 다를 수 있어 대표 하나가 아닌 목록 전체와 대조한다.
    pub service_domains: Vec<String>,
    /// 등록 문서의 자기신고 이름(`data:` URI일 때만, 승인 창에는 표시하지 않음).
    pub declared_name: String,
    /// 피드백을 남긴 클라이언트 수(무허가). 조회 실패(`None`)와 0건을 구분한다.
    pub feedback_clients: Option<u32>,
}

/// 승인 창·결과에 전달하는 온체인 대조 사실.
/// `wallet_check`: match | differs | unset | unknown, `domain_check`: match | differs | unknown.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AgentTrust {
    pub agent_id: u64,
    pub chain_id: u64,
    pub registered: bool,
    pub wallet: String,
    pub wallet_check: String,
    pub uri_domain: String,
    /// 실제 결제 헤더를 전송하는 최종 요청 URL의 호스트(서버 402 주장값 사용 금지).
    pub resource_domain: String,
    pub domain_check: String,
    /// 피드백 클라이언트 수(`None`은 조회 실패).
    pub feedback_clients: Option<u32>,
}

/// settings.json의 ERC-8004 조회 활성화 여부(`policy::agent_lookup_for`, 기본 켜짐).
pub fn lookup_enabled() -> bool {
    let Ok(dir) = jigap_dir() else {
        return true;
    };
    policy::agent_lookup_for(&policy::SettingsFile::read(&dir.join("settings.json")))
}

/// 컨트랙트 호출 실패가 revert(미등록 토큰)인지 판별한다(네트워크 실패를 미등록으로 오탐 방지).
fn is_revert(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("revert") || e.contains("execution error")
}

/// URL에서 호스트를 추출한다(소문자 정규화, userinfo·포트·선행 `www.` 제거). 스킴이 없으면 None.
pub fn host_of(url: &str) -> Option<String> {
    let s = url.trim();
    let (_, rest) = s.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // authority에 공백이 포함되면 깨진 URL이므로 정규화하지 않고 거부한다.
    if authority.chars().any(char::is_whitespace) {
        return None;
    }
    // userinfo@host 형태에서 마지막 `@` 뒤를 취한다.
    let hostport = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    // IPv6 리터럴은 대괄호까지 유지하고, 그 외는 포트(`:`) 앞을 취한다.
    let host = match hostport.find(']') {
        Some(close) => &hostport[..=close],
        None => hostport.split(':').next().unwrap_or(hostport),
    };
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':'))
    {
        return None;
    }
    let host = match host.strip_prefix("www.") {
        Some(h) => h.to_string(),
        None => host,
    };
    (!host.is_empty()).then_some(host)
}

/// RFC 2397 `data:` URI용 퍼센트 디코딩(UTF-8 검증은 호출자 책임).
/// form 인코딩이 아니므로 `+`는 유지하고, 깨진 `%` 시퀀스는 임의 치환 없이 원문을 남겨 JSON 파싱에서 거른다.
fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// `data:` URI 본문을 문자열로 디코딩한다(웹 요청 없음).
fn decode_data_uri(uri: &str) -> Option<String> {
    let (meta, payload) = uri.split_once(',')?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        // 비-base64 `data:` URI 본문은 RFC 2397 퍼센트 인코딩이다.
        return String::from_utf8(percent_decode(payload)).ok();
    }
    let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = B64
        .decode(&cleaned)
        .ok()
        .or_else(|| B64_NP.decode(&cleaned).ok())?;
    if bytes.len() > MAX_URI_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// 등록 JSON의 `services[]`에서 http(s) 호스트를 추출한다(`name == "web"` 우선, 중복 제거, 상한 적용).
fn service_domains_from_registration(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(services) = v.get("services").and_then(|s| s.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut push = |h: String| {
        if out.len() < MAX_SERVICE_DOMAINS && !out.contains(&h) {
            out.push(h);
        }
    };
    for web_only in [true, false] {
        for s in services {
            let name = s.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if web_only != name.eq_ignore_ascii_case("web") {
                continue;
            }
            let ep = s.get("endpoint").and_then(|e| e.as_str()).unwrap_or("");
            let low = ep.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") {
                if let Some(h) = host_of(ep) {
                    push(h);
                }
            }
        }
    }
    out
}

/// `tokenURI`에서 기재 서비스 도메인 목록을 추출한다.
/// `data:` URI만 파싱하며 `http(s)`·`ipfs:` 등은 웹 요청 없이 빈 목록을 반환한다
/// (`http(s)` 호스트는 메타데이터 저장소일 뿐 서비스 도메인이 아님).
pub fn domains_from_token_uri(uri: &str) -> Vec<String> {
    let s = uri.trim();
    if s.is_empty() || s.len() > MAX_URI_BYTES {
        return Vec::new();
    }
    if !s.to_ascii_lowercase().starts_with("data:") {
        return Vec::new();
    }
    decode_data_uri(s)
        .map(|json| service_domains_from_registration(&json))
        .unwrap_or_default()
}

/// `data:` URI 등록 문서의 자기신고 이름을 추출한다(제어문자 제거·길이 제한, MCP 결과 전용).
pub fn name_from_token_uri(uri: &str) -> Option<String> {
    let s = uri.trim();
    if s.is_empty() || s.len() > MAX_URI_BYTES || !s.to_ascii_lowercase().starts_with("data:") {
        return None;
    }
    let json = decode_data_uri(s)?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    let name = v.get("name")?.as_str()?;
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// 두 주소 문자열이 대소문자 무관하게 일치하는지 판별한다(빈 값 제외).
fn same_addr(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && !b.is_empty() && a.eq_ignore_ascii_case(b)
}

/// 온체인 기록을 실제 결제 대상과 대조한다.
/// `resource`에는 서버 주장값이 아닌 실제 402 응답의 최종 URL을 넘겨야 한다.
pub fn trust_from(rec: &AgentRecord, pay_to: &str, resource: &str) -> AgentTrust {
    let wallet_check = if !rec.registered {
        "unknown"
    } else if rec.wallet.is_empty() {
        "unset"
    } else if same_addr(&rec.wallet, pay_to) {
        "match"
    } else {
        "differs"
    };

    let resource_domain = host_of(resource).unwrap_or_default();
    let domain_check =
        if !rec.registered || rec.service_domains.is_empty() || resource_domain.is_empty() {
            "unknown"
        } else if rec.service_domains.contains(&resource_domain) {
            "match"
        } else {
            "differs"
        };

    AgentTrust {
        agent_id: rec.agent_id,
        chain_id: rec.chain_id,
        registered: rec.registered,
        wallet: rec.wallet.clone(),
        wallet_check: wallet_check.to_string(),
        uri_domain: rec.uri_domain.clone(),
        resource_domain,
        domain_check: domain_check.to_string(),
        feedback_clients: rec.feedback_clients,
    }
}

/// 활성 체인의 ERC-8004 레지스트리에서 에이전트 기록을 조회한다(타임아웃 적용).
pub async fn lookup(agent_id: u64) -> Result<AgentRecord, String> {
    tokio::time::timeout(LOOKUP_TIMEOUT, lookup_inner(agent_id))
        .await
        .map_err(|_| {
            ts!(
                "에이전트 조회가 시간 안에 끝나지 않았어요(10초).",
                "The agent lookup didn't finish in time (10s)."
            )
            .to_string()
        })?
}

async fn lookup_inner(agent_id: u64) -> Result<AgentRecord, String> {
    let chain = active_chain();
    let identity = chain.erc8004_identity.ok_or_else(|| {
        ts!(
            "이 네트워크에는 ERC-8004 레지스트리가 없어요.",
            "There is no ERC-8004 registry on this network."
        )
        .to_string()
    })?;

    let provider = ProviderBuilder::new()
        .connect(&effective_rpc())
        .await
        .map_err(|e| {
            tf!(
                "RPC 연결 실패: {}",
                "Couldn't reach the RPC server: {}",
                redact_urls(&e.to_string())
            )
        })?;

    // 지정 RPC의 체인 ID가 활성 체인과 일치하는지 먼저 검증해 타 체인 레지스트리 오독을 막는다.
    let got = alloy::providers::Provider::get_chain_id(&provider).await.map_err(|e| {
        tf!(
            "RPC 체인 확인 실패: {}",
            "Couldn't check the RPC's chain: {}",
            redact_urls(&e.to_string())
        )
    })?;
    if got != chain.chain_id {
        return Err(tf!(
            "지정한 RPC 가 다른 체인(id {})에 붙어 있어 에이전트를 조회하지 않았어요.",
            "The custom RPC is on a different chain (id {}), so the agent wasn't looked up.",
            got
        ));
    }

    let id = U256::from(agent_id);
    let registry = IIdentityRegistry::new(identity, &provider);

    // `ownerOf` revert는 미등록으로 처리하고, 그 외 통신 오류는 에러로 전파한다.
    let owner = match registry.ownerOf(id).call().await {
        Ok(a) => a,
        Err(e) => {
            let msg = e.to_string();
            if is_revert(&msg) {
                return Ok(AgentRecord {
                    agent_id,
                    chain_id: chain.chain_id,
                    registered: false,
                    owner: String::new(),
                    wallet: String::new(),
                    token_uri: String::new(),
                    uri_domain: String::new(),
                    service_domains: Vec::new(),
                    declared_name: String::new(),
                    feedback_clients: None,
                });
            }
            return Err(tf!(
                "에이전트 조회 실패: {}",
                "Couldn't read the agent record: {}",
                redact_urls(&msg)
            ));
        }
    };

    // 등록 확인 후 나머지 세 호출을 병렬 수행한다.
    let reputation = chain.erc8004_reputation;
    let (uri, wallet, clients) = tokio::join!(
        async { registry.tokenURI(id).call().await },
        async { registry.getAgentWallet(id).call().await },
        async {
            match reputation {
                Some(rep) => IReputationRegistry::new(rep, &provider)
                    .getClients(id)
                    .call()
                    .await
                    .map(|v| v.len()),
                None => Ok(0),
            }
        }
    );

    // 등록된 에이전트의 tokenURI·wallet 조회 실패를 빈 값으로 접으면 불일치 경고가 은폐되므로 에러로 반환한다.
    let token_uri = uri.map_err(|e| {
        tf!(
            "에이전트 URI 조회 실패: {}",
            "Couldn't read the agent URI: {}",
            redact_urls(&e.to_string())
        )
    })?;
    let wallet_addr = wallet.map_err(|e| {
        tf!(
            "등록 지갑 조회 실패: {}",
            "Couldn't read the registered wallet: {}",
            redact_urls(&e.to_string())
        )
    })?;
    let wallet = if wallet_addr == Address::ZERO {
        String::new() // 미설정(0x0)
    } else {
        wallet_addr.to_string()
    };
    // 피드백 조회 실패는 신원 대조를 막지 않고 `None`(모름)으로 남긴다.
    let feedback_clients = clients.ok().map(|n| n.min(u32::MAX as usize) as u32);

    let service_domains = domains_from_token_uri(&token_uri);
    Ok(AgentRecord {
        agent_id,
        chain_id: chain.chain_id,
        registered: true,
        owner: owner.to_string(),
        uri_domain: service_domains.first().cloned().unwrap_or_default(),
        service_domains,
        declared_name: name_from_token_uri(&token_uri).unwrap_or_default(),
        token_uri,
        wallet,
        feedback_clients,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_reads_the_host_only() {
        assert_eq!(host_of("https://api.example.com/x/y?z=1").as_deref(), Some("api.example.com"));
        assert_eq!(host_of("http://Example.COM").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://www.example.com/").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://example.com:8443/p").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://user:pw@example.com/p").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://example.com./").as_deref(), Some("example.com")); // 루트 점 제거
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
        assert_eq!(domains_from_token_uri(&uri), vec!["clawnews.io", "github.com"]);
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
        assert_eq!(t.domain_check, "unknown", "대조할 URL 이 없으면 모름이어야 한다");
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
                'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '~' | '/' | ':' => {
                    c.to_string()
                }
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
        assert!(is_revert("server returned an error response: execution reverted"));
        assert!(is_revert("Execution Reverted"));
        assert!(!is_revert("over rate limit"));
        assert!(!is_revert("error sending request for url"));
        assert!(!is_revert("connection closed before message completed"));
    }
}
