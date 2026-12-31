// AI 에이전트 신원·요청 서명·위임장·조달 영수증의 공용 형식.
// 서명과 검증(secp256k1 EIP-191)은 각 크레이트가 alloy로 수행하고, 여기서는 결정적 바이트와 스키마만 정한다.

use crate::TaintEvidence;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// MCP 사이드카가 자신의 에이전트 id를 읽는 환경변수.
pub const AGENT_ENV: &str = "KURA_AGENT";
/// 격리 자동화 워커(`kura worker`)의 에이전트 id.
pub const WORKER_AGENT_ID: &str = "kura-worker";
/// 공식 지원 에이전트 id(화면·문서 표기 순서와 같다).
pub const AGENT_IDS: [&str; 6] = [
    "antigravity",
    "claude-code",
    "codex",
    "claude-desktop",
    "cursor",
    WORKER_AGENT_ID,
];
/// 사용자 지정 에이전트 id 접두사(`custom-<slug>`).
pub const CUSTOM_AGENT_PREFIX: &str = "custom-";
/// 봉인 등록부에 올릴 수 있는 에이전트 최대 수.
pub const MAX_REGISTERED_AGENTS: usize = 32;
pub const AGENTS_DIR: &str = "agents";
pub const AGENTS_FILE: &str = "agents.json";
pub const AGENTS_FILE_VERSION: u32 = 1;
pub const AGENT_KEY_VERSION: u32 = 1;
pub const AGENT_KEY_MAX_BYTES: u64 = 4 * 1024;
pub const AGENTS_FILE_MAX_BYTES: u64 = 256 * 1024;
/// 프로젝트 이름 상한(문자 수).
pub const PROJECT_MAX_CHARS: usize = 64;

pub fn is_official_agent_id(id: &str) -> bool {
    AGENT_IDS.contains(&id)
}

/// `custom-<slug>` 형식 검증 — slug는 1~32자 ASCII 소문자·숫자로 시작·끝나고 내부 단일 `-`만 허용한다.
pub fn is_custom_agent_id(id: &str) -> bool {
    let Some(slug) = id.strip_prefix(CUSTOM_AGENT_PREFIX) else {
        return false;
    };
    let bytes = slug.as_bytes();
    if !(1..=32).contains(&bytes.len()) {
        return false;
    }
    let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    alnum(bytes[0])
        && alnum(bytes[bytes.len() - 1])
        && bytes.iter().all(|&b| alnum(b) || b == b'-')
        && !slug.contains("--")
}

pub fn agent_id_ok(id: &str) -> bool {
    is_official_agent_id(id) || is_custom_agent_id(id)
}

pub fn agent_key_path(dir: &Path, id: &str) -> Option<PathBuf> {
    agent_id_ok(id).then(|| dir.join(AGENTS_DIR).join(format!("{id}.key")))
}

/// 제어·방향 문자가 없고 앞뒤 공백이 없는 1~64자 이름만 프로젝트로 인정한다.
pub fn project_ok(name: &str) -> bool {
    let n = name.chars().count();
    (1..=PROJECT_MAX_CHARS).contains(&n)
        && name.trim() == name
        && !crate::has_unsafe_control_chars(name)
}

/// `~/.kura/agents/<id>.key`(0600). 지갑 비밀이 아니라 요청 출처를 가리는 서명 키다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentKeyFile {
    pub v: u32,
    pub id: String,
    /// `0x` + 64자리 소문자 hex 개인키.
    pub secret: String,
}

/// 봉인 대상 에이전트 등록부(`~/.kura/agents.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AgentsFile {
    pub v: u32,
    pub agents: BTreeMap<String, RegisteredAgent>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegisteredAgent {
    /// 소문자 `0x` EVM 주소.
    pub address: String,
    pub registered_at: u64,
    /// 체인 ID → 현재 위임장 판의 `keccak256(mandate_signing_bytes(message))`(소문자 hex 64자).
    /// 위임장이 없는 체인은 항목이 없다. 봉인되므로 판을 지우거나 되감으면 검증에서 드러난다.
    #[serde(default)]
    pub mandate_heads: BTreeMap<u64, String>,
}

/// 봉인 `agents_hash`의 원상(preimage). 등록부 부재는 빈 바이트(`keccak256("")`)로 기존 봉인과 호환된다.
pub fn agents_hash_preimage(agents: Option<&BTreeMap<String, RegisteredAgent>>) -> Vec<u8> {
    let Some(agents) = agents else {
        return Vec::new();
    };
    let mut out = vec![0x01];
    out.extend(serde_json::to_vec(agents).expect("BTreeMap of plain structs serializes"));
    out
}

/// 결제 요청에 붙는 에이전트 서명.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentSig {
    pub id: String,
    /// 서명 키의 소문자 `0x` 주소.
    pub address: String,
    /// `0x` + 65바이트 hex(r‖s‖v, v∈{27,28}).
    pub sig: String,
}

/// 요청 서명 범위. 임대(`lease`)·결과 프로토콜·ERC-8004 대조 결과를 뺀 모든 결제 필드를 담는다.
pub struct RequestFields<'a> {
    pub id: &'a str,
    pub created: u64,
    pub kind: &'a str,
    pub token: &'a str,
    pub to: &'a str,
    pub amount: &'a str,
    pub memo: &'a str,
    pub resource: &'a str,
    pub chain_id: u64,
    pub account: u32,
    pub from: &'a str,
    pub project: &'a str,
    pub taint: &'a TaintEvidence,
    /// 무인 자율 승인만 허용하는 요청. 거짓이면 서명 바이트가 이전 판과 같다.
    pub headless_auto_only: bool,
}

fn push(out: &mut Vec<u8>, part: &[u8]) {
    out.extend_from_slice(&(part.len() as u32).to_be_bytes());
    out.extend_from_slice(part);
}

/// 에이전트 요청 서명 메시지(EIP-191로 감싸 서명한다).
pub fn request_message(f: &RequestFields) -> Vec<u8> {
    let mut out = b"Kura/agent-request/v1\0".to_vec();
    for part in [
        f.id,
        &f.created.to_string(),
        f.kind,
        f.token,
        f.to,
        f.amount,
        f.memo,
        f.resource,
        &f.chain_id.to_string(),
        &f.account.to_string(),
        f.from,
        f.project,
        if f.taint.taint_checked { "1" } else { "0" },
    ] {
        push(&mut out, part.as_bytes());
    }
    match &f.taint.tainted_from {
        None => push(&mut out, b"-"),
        Some(s) => {
            push(&mut out, b"+");
            push(&mut out, s.as_bytes());
        }
    }
    if f.headless_auto_only {
        push(&mut out, b"headless_auto_only=1");
    }
    out
}

/// 서명된 문서(위임장·영수증). 검증은 받은 `message` 원문 그대로 수행하고 재직렬화하지 않는다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignedNote {
    pub message: String,
    /// 소문자 `0x` 서명자 주소.
    pub signer: String,
    /// `0x` + 65바이트 hex.
    pub sig: String,
}

pub const MANDATE_KIND: &str = "kura.mandate";
pub const RECEIPT_KIND: &str = "kura.receipt";
pub const MANDATE_MAX_SELLERS: usize = 16;
pub const MANDATE_MAX_DAYS: u64 = 3650;

/// 위임장 서명 바이트(계정 0 키, EIP-191). 접두사로 영수증과 도메인을 분리한다.
pub fn mandate_signing_bytes(message: &str) -> Vec<u8> {
    [b"Kura/mandate/v1\0".as_slice(), message.as_bytes()].concat()
}

/// 영수증 서명 바이트(에이전트 키, EIP-191).
pub fn receipt_signing_bytes(message: &str) -> Vec<u8> {
    [b"Kura/receipt/v1\0".as_slice(), message.as_bytes()].concat()
}

/// AI 예산(위임장) 한 판. 필드 선언 순서가 곧 직렬화 순서다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MandateBody {
    pub v: u32,
    pub kind: String,
    /// `m-<issued_at>-<8 hex>`.
    pub id: String,
    pub chain_id: u64,
    /// 계정 0 소문자 주소(서명자와 같아야 한다).
    pub owner: String,
    pub agent: String,
    /// 발급 시점 등록 키 주소. 키를 바꾸면 이 판은 무효다.
    pub agent_address: String,
    /// USDC 최소 단위 십진 문자열. 총액은 0보다 커야 한다.
    pub budget: String,
    /// USDC 최소 단위 십진 문자열, "0"이면 일일 한도 없음.
    pub daily: String,
    /// 정규화 origin(`https://host[:port]`) 또는 소문자 EVM 주소. 빈 목록은 판매자 제한 없음.
    pub sellers: Vec<String>,
    /// 0이면 기한 없음.
    pub expires_at: u64,
    pub issued_at: u64,
    /// 직전 판의 `id`(첫 판은 빈 문자열).
    pub prev: String,
    pub revoked: bool,
    /// 세션 자율 승인 건당 한도(USDC 최소 단위). 없으면 이 에이전트는 자율 승인하지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_per_tx: Option<String>,
}

/// 위임장 판매자 항목을 정규화한다(EVM 주소 또는 경로 없는 http(s) origin).
pub fn normalize_seller(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.starts_with("0x") || s.starts_with("0X") {
        return crate::normalize_evm_address(s);
    }
    let (scheme, rest) = s.split_once("://").ok_or("Seller must be an origin or address")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return Err("Seller origin must not include a path, query or credentials".into());
    }
    // IPv6 리터럴(`[..]`) 안의 콜론은 포트 구분자가 아니다. 대괄호 없는 다중 콜론은 거부한다.
    let split_at = match rest.strip_prefix('[') {
        Some(v6) => v6.find(']').map(|i| i + 2),
        None => {
            if rest.matches(':').count() > 1 {
                return Err("Invalid seller host".into());
            }
            rest.rfind(':')
        }
    };
    let (host, port) = match split_at.filter(|&i| i < rest.len() && rest.as_bytes()[i] == b':') {
        Some(i) => {
            let port = rest[i + 1..].parse::<u16>().map_err(|_| "Invalid seller port")?;
            (&rest[..i], Some(port))
        }
        None => (rest, None),
    };
    crate::normalize_origin_parts(scheme, host, port, false)
}

/// 조달 영수증 본문. 정산이 확인되고 본문을 끝까지 받은 결제에만 에이전트 키로 서명한다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReceiptBody {
    pub v: u32,
    pub kind: String,
    pub chain_id: u64,
    /// x402 인가 nonce(내역 `detail`과 같은 값).
    pub nonce: String,
    #[serde(default)]
    pub settle_tx: String,
    pub pay_to: String,
    /// USDC 십진 문자열(내역 `amount`와 같은 값).
    pub amount: String,
    pub method: String,
    /// 쿼리·인증정보를 지운 리소스 URL.
    pub url: String,
    pub received_at: u64,
    /// 응답 본문 SHA-256(소문자 hex 64자).
    pub sha256: String,
    pub bytes: u64,
    pub content_type: String,
    #[serde(default)]
    pub project: String,
    pub agent: String,
}
