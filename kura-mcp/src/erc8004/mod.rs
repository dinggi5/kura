// ERC-8004(Trustless Agents) 읽기 전용 온체인 조회.
//
// IdentityRegistry v2는 주소 → 에이전트 역조회와 인덱싱된 이벤트를 제공하지 않으므로,
// 호출자가 전달한 agent_id의 온체인 기록을 읽어 실제 수취 주소·결제 URL 도메인과 대조한다.
// - 온체인 읽기만 수행한다(http(s) tokenURI는 웹 요청하지 않고 data: URI만 파싱).
// - 안전 판정 없이 일치/불일치/모름 사실만 반환한다(등록·피드백은 무허가).
// - 자기신고 이름(`declared_name`)은 사칭 방지를 위해 승인 창에 쓰지 않고 MCP 결과에만 포함한다.

use serde::{Deserialize, Serialize};

use crate::policy;
use crate::wallet::jigap_dir;

mod parse;
mod rpc;
#[cfg(test)]
mod tests;

pub use parse::{domains_from_token_uri, host_of, name_from_token_uri, trust_from};
pub use rpc::lookup;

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
