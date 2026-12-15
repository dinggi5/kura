// ~/.jigap 파일 해석과 공용 규칙의 단일 정본.
// GUI(src-tauri)와 MCP·CLI(kura-mcp)가 별도 크레이트 없이 `#[path]`로 같은 파일을 컴파일하므로
// 외부 의존은 std·serde·serde_json으로 제한하고 순수 규칙과 파일 IO 판정만 둔다.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// --- 체인 ID ---

/// Base Sepolia (테스트넷). 기존 파일명 호환을 위해 데이터 파일에 접미사를 생략한다.
pub const BASE_SEPOLIA_ID: u64 = 84_532;
/// Base 메인넷 (실제 자금). 신규 설치의 기본 체인(선택 규칙은 `chain_id_for` 참조).
pub const BASE_MAINNET_ID: u64 = 8453;
/// 지원하는 체인 ID 목록. 체인을 추가하면 양쪽 크레이트의 ChainConfig 탐색과 함께 갱신한다.
pub const SUPPORTED_CHAIN_IDS: [u64; 2] = [BASE_SEPOLIA_ID, BASE_MAINNET_ID];

/// 지원이 종료된 Arc 체인 ID인지 판별한다(Base 안전 폴백 안내용).
#[allow(dead_code)]
pub fn is_legacy_arc_chain(chain_id: u64) -> bool {
    matches!(chain_id, 5042 | 5_042_002)
}

// --- 데이터 디렉터리 ---

/// 홈 아래 데이터 디렉터리 이름. GUI와 MCP가 같은 경로를 보도록 단일 상수로 유지한다.
pub const JIGAP_DIR_NAME: &str = ".jigap";

/// 홈 경로 아래 데이터 디렉터리 경로를 반환한다.
pub fn jigap_dir_in(home: &Path) -> PathBuf {
    home.join(JIGAP_DIR_NAME)
}

// --- 지갑 유무 ---

/// 암호화본(wallet.enc) 또는 평문(wallet.json) 지갑 파일 존재 여부.
/// settings.json이 없을 때 신규 설치와 기존 사용자를 가르는 기준이다.
pub fn wallet_exists_in(dir: &Path) -> bool {
    dir.join("wallet.enc").exists() || dir.join("wallet.json").exists()
}

// --- settings.json: 체인 ---

/// settings.json 읽기 결과. 신규 기본이 메인넷이므로 없음(Missing)과 읽기 실패(Unreadable)를 구분한다.
#[derive(Debug, PartialEq)]
pub enum SettingsFile {
    /// 파일이 없음.
    Missing,
    /// 파일이 있으나 읽지 못함(권한 등). 손상된 파일과 동일하게 보수적으로 처리한다.
    Unreadable,
    /// 파일 본문(유효성은 호출자가 파싱 시 판정).
    Text(String),
}

impl SettingsFile {
    /// `NotFound`만 Missing, 그 외 IO 실패는 Unreadable로 분류한다.
    pub fn read(path: &Path) -> SettingsFile {
        match std::fs::read_to_string(path) {
            Ok(text) => SettingsFile::Text(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SettingsFile::Missing,
            Err(_) => SettingsFile::Unreadable,
        }
    }
}

/// 다른 필드를 무시하고 `chain_id`만 읽는 뷰. 다른 필드가 손상되어도 송금 경로와 UI가 같은 체인을 보도록 한다.
#[derive(Deserialize)]
struct ChainSel {
    chain_id: u64,
}

/// settings.json 본문에서 `chain_id`를 읽는다(파싱 실패·누락 시 테스트넷).
/// 미지원 ID를 정규화하지 않고 그대로 반환해 UI가 폴백 안내를 표시할 수 있게 한다.
pub fn chain_id_in(text: &str) -> u64 {
    serde_json::from_str::<ChainSel>(text)
        .map(|c| c.chain_id)
        .unwrap_or(BASE_SEPOLIA_ID)
}

/// 사용자가 선택한 체인 ID를 결정한다.
/// - Missing + 지갑 없음 → 메인넷(신규 기본), Missing + 지갑 있음 → 테스트넷(기존 설치 보호)
/// - Unreadable → 테스트넷(보수적), Text → `chain_id_in`
///
/// `wallet_exists`는 파일이 없을 때만 호출된다.
pub fn chain_id_for(file: &SettingsFile, wallet_exists: impl FnOnce() -> bool) -> u64 {
    match file {
        SettingsFile::Missing if wallet_exists() => BASE_SEPOLIA_ID,
        SettingsFile::Missing => BASE_MAINNET_ID,
        SettingsFile::Unreadable => BASE_SEPOLIA_ID,
        SettingsFile::Text(text) => chain_id_in(text),
    }
}

// --- settings.json: RPC ---

/// settings.json 본문에서 사용자 지정 RPC를 읽는다(앞뒤 공백 제거, 없거나 오류 시 빈 값 = 공식 RPC).
/// `chain_id`가 미지원·손상(중복 키·타입 불일치·null)이면 지정 RPC도 버린다.
/// 체인이 Sepolia로 폴백된 상태에서 메인넷 RPC가 남으면 잘못된 체인으로 서명·송금될 수 있기 때문이다.
/// `chain_id`가 없는 구버전 파일은 Sepolia 기준이므로 유지한다.
pub fn rpc_url_in(text: &str) -> String {
    let Ok(sel) = serde_json::from_str::<RpcSel>(text) else {
        return String::new();
    };
    let chain_known = match sel.chain_id {
        None => true, // 구버전 파일(Sepolia 기본)
        Some(id) => SUPPORTED_CHAIN_IDS.contains(&id),
    };
    if chain_known {
        sel.rpc_url.trim().to_string()
    } else {
        String::new()
    }
}

/// `rpc_url_in`용 뷰. 다른 필드는 무시하되 `chain_id`·`rpc_url`은 중복 키와 타입 불일치를 거부한다.
/// `chain_id` 누락은 허용하지만 명시적 `null`은 `present_u64`로 거부한다.
#[derive(Deserialize)]
struct RpcSel {
    #[serde(default, deserialize_with = "present_u64")]
    chain_id: Option<u64>,
    #[serde(default)]
    rpc_url: String,
}

/// 필드가 존재하면 u64여야 한다(null·문자열·실수 거부). 누락 시에만 None.
fn present_u64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(d).map(Some)
}

/// settings.json에서 사용자 지정 RPC를 읽는다. 없거나 못 읽으면 빈 값(공식 RPC).
pub fn rpc_url_for(file: &SettingsFile) -> String {
    match file {
        SettingsFile::Missing | SettingsFile::Unreadable => String::new(),
        SettingsFile::Text(text) => rpc_url_in(text),
    }
}

/// 지정 RPC와 활성 체인의 공식 RPC 중 사용할 엔드포인트를 고른다.
/// `forced_other_chain`(예: `KURA_CHAIN_ID`가 settings와 다른 체인을 강제)이면
/// settings의 커스텀 RPC는 다른 체인의 엔드포인트이므로 버리고 공식 RPC를 사용한다.
pub fn pick_rpc(custom: &str, forced_other_chain: bool, default_rpc: &str) -> String {
    if custom.is_empty() || forced_other_chain {
        default_rpc.to_string()
    } else {
        custom.to_string()
    }
}

// --- settings.json: ERC-8004 조회 ---

/// `agent_lookup`만 읽는 뷰. 기존 RPC 연결로 읽기 호출만 추가하므로 기본값은 켜짐이다.
#[derive(Deserialize)]
struct LookupSel {
    #[serde(default = "yes")]
    agent_lookup: bool,
}

fn yes() -> bool {
    true
}

/// settings.json 본문에서 ERC-8004 조회 활성화 여부를 읽는다. 누락·파싱 실패 시 켜짐.
pub fn agent_lookup_in(text: &str) -> bool {
    serde_json::from_str::<LookupSel>(text)
        .map(|s| s.agent_lookup)
        .unwrap_or(true)
}

/// 파일에서 ERC-8004 조회 활성화 여부를 읽는다. 없거나 못 읽으면 켜짐(GUI와 MCP 공통 판정).
pub fn agent_lookup_for(file: &SettingsFile) -> bool {
    match file {
        SettingsFile::Missing | SettingsFile::Unreadable => true,
        SettingsFile::Text(text) => agent_lookup_in(text),
    }
}

// --- 데이터 파일 이름 ---

/// 체인별 데이터 파일 이름을 반환한다.
/// 기존 파일명 호환을 위해 Base Sepolia는 접미사를 생략하고, 그 외 체인은 `-{chain_id}`를 붙인다.
/// 호출자는 정규화된 지원 `chain_id`를 넘겨야 하며, 미지원 ID가 넘어오면 한도·신뢰 목록 파일이 분리된다.
pub fn chain_file_name(chain_id: u64, stem: &str) -> String {
    if chain_id == BASE_SEPOLIA_ID {
        format!("{stem}.json")
    } else {
        format!("{stem}-{chain_id}.json")
    }
}

/// 계정별 데이터 파일 이름을 반환한다. 계정 0은 기존 이름 그대로, 그 외는 `-a{n}` 접미를 붙인다.
pub fn account_file_name(chain_base: &str, index: u32) -> String {
    match index {
        0 => chain_base.to_string(),
        n => format!("{}-a{n}.json", chain_base.trim_end_matches(".json")),
    }
}

// --- 계정 ---

/// HD 파생 경로(`m/44'/60'/0'/0/n`) 기준 계정 항목(공개 정보).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Account {
    /// 파생 인덱스(0은 최초 생성 계정).
    pub index: u32,
    pub address: String,
    #[serde(default)]
    pub label: String,
}

/// 계정 목록을 인덱스 순으로 정규화하고 중복 인덱스를 제거한다.
/// 하위 호환을 위해 계정 0은 항상 포함하며 주소는 `address` 필드를 정본으로 삼는다(라벨만 목록 값 유지).
pub fn normalize_accounts(address: &str, listed: &[Account]) -> Vec<Account> {
    let mut list: Vec<Account> = listed.iter().filter(|a| a.index != 0).cloned().collect();
    let zero_label = listed
        .iter()
        .find(|a| a.index == 0)
        .map(|a| a.label.clone())
        .unwrap_or_default();
    list.push(Account {
        index: 0,
        address: address.to_string(),
        label: zero_label,
    });
    list.sort_by_key(|a| a.index);
    list.dedup_by_key(|a| a.index);
    list
}

/// 활성 계정을 반환한다. `active`가 목록에 없으면 계정 0으로 폴백한다.
pub fn pick_active(list: &[Account], active: u32) -> Account {
    list.iter()
        .find(|a| a.index == active)
        .or_else(|| list.iter().find(|a| a.index == 0))
        .or_else(|| list.first())
        .cloned()
        .expect("normalize_accounts 는 계정 0 을 항상 넣는다")
}

// --- 거래 내역 ---

/// 송금 시도 1건의 감사 로그(GUI가 기록, MCP·CLI가 읽기). 하위 호환을 위해 신규 필드는 `#[serde(default)]`를 붙인다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HistoryEntry {
    /// 유닉스 초.
    pub ts: u64,
    /// "ETH" | "USDC".
    pub token: String,
    /// 받는 주소(입금 항목에서는 보낸 주소).
    pub to: String,
    /// 십진수 금액 문자열.
    pub amount: String,
    /// 상태 값:
    /// - `"sent"` | `"settled"` | `"received"`: 온체인 반영 완료
    /// - `"signed"`: x402 서명 완료, 정산 대기
    /// - `"blocked"` | `"failed"` | `"settle_failed"`: 차단·실패
    /// - `"unknown"`: 제출·정산 결과 미확인(한도 미환불)
    /// - `"reverted"` | `"expired"`: 온체인 미반영 확정(한도 환불 검토 대상)
    pub status: String,
    /// 상태별 부가 값: `sent`·`unknown`·`reverted`·`received`=tx 해시, `blocked`·`failed`=사유, `signed`·`settled`·`expired`=인가 nonce.
    pub detail: String,
    /// x402 정산 tx 해시(정산 전에는 빈 문자열).
    #[serde(default)]
    pub settle_tx: String,
    /// 항목 고유 ID. 같은 초·금액·사유인 두 기록이 아카이브 중복 검사에서 합쳐지지 않게 구분한다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// 보낸 계정 주소(소유자 식별). 시드 교체 후 다른 지갑 기록이 섞이지 않도록 항목마다 기록한다.
    /// 구버전 기록(빈 값)은 소유자 필터를 통과한다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// 온체인 영수증 또는 `authorizationState`로 최종 상태가 확정되었는지 여부.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// 한도를 예약한 UTC 일 번호. 온체인 미반영 확정 시 이 날의 사용액만 환불한다.
    /// 0(구버전·예약 없음)이면 기록 시각 기준으로 추정한다.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub reserved_day: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// 항목이 `owner` 소유인지 판별한다(항목의 `from` 또는 `owner`가 비어 있으면 참).
pub fn history_owned_by(e: &HistoryEntry, owner: &str) -> bool {
    e.from.is_empty() || owner.is_empty() || e.from.eq_ignore_ascii_case(owner)
}

/// 본 내역 파일이 유지하는 최신 기록 상한. 초과분은 보관 파일로 이동한다.
pub const HISTORY_HOT_CAP: usize = 200;

/// 보관 파일 경로(`history*.json` → `history*.archive.jsonl`, 오래된 순 1줄 1건 추가).
pub fn history_archive_path(hot: &Path) -> PathBuf {
    hot.with_extension("archive.jsonl")
}

/// 보관 파일의 기록을 최신순으로 읽는다. 없거나 손상된 줄은 건너뛴다.
/// 쓰기 중단으로 멀티바이트 UTF-8이 잘린 줄이 있어도 나머지 기록이 읽히도록 바이트 단위로 읽어 손실 디코드한다.
pub fn read_history_archive(path: &Path) -> Vec<HistoryEntry> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let raw = String::from_utf8_lossy(&bytes);
    let mut list: Vec<HistoryEntry> = raw
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    list.reverse();
    list
}

/// 보낸 기록 중 최신 `want`건을 최신순으로 읽는다(본 파일이 부족할 때만 보관 파일을 연다).
/// `owner`가 비어 있지 않으면 다른 소유자 기록을 제외한다.
pub fn read_sent_history(hot: &Path, want: usize, owner: &str) -> Vec<HistoryEntry> {
    let mut list: Vec<HistoryEntry> = std::fs::read_to_string(hot)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<HistoryEntry>>(&s).ok())
        .unwrap_or_default();
    list.retain(|e| history_owned_by(e, owner));
    if list.len() < want {
        list.extend(
            read_history_archive(&history_archive_path(hot))
                .into_iter()
                .filter(|e| history_owned_by(e, owner)),
        );
    }
    list.truncate(want);
    list
}

// --- 입금 기록 ---

/// 온체인에서 탐지한 입금 1건(GUI가 기록, GUI·MCP·CLI가 읽기).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Deposit {
    /// 블록 시각(유닉스 초).
    pub ts: u64,
    /// "USDC" | "ETH".
    pub token: String,
    /// 보낸 주소(컨트랙트 내부 전송 등 불명 시 빈 문자열).
    pub from: String,
    /// 십진수 금액(끝의 0 제거).
    pub amount: String,
    /// 트랜잭션 해시(내부 전송 등 불명 시 빈 문자열).
    pub tx: String,
    pub block: u64,
    /// 중복 방지 키(`tx:로그번호`, `eth:tx`, `eth-int:블록`).
    pub key: String,
}

/// 입금 기록 파일. 시드 교체 후 다른 지갑의 입금이 섞이지 않도록 소유자 주소를 함께 저장한다.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DepositLog {
    pub address: String,
    /// 최신순.
    pub items: Vec<Deposit>,
}

/// 입금 기록 파일을 읽는다. 파일 없음은 `Ok(None)`, 읽기·파싱 실패는 `Err`로 구분한다.
/// 손상된 파일을 빈 목록으로 덮어쓰면 이미 스캔 커서가 지난 과거 입금이 영구 유실되기 때문이다.
pub fn read_deposit_log(path: &Path) -> Result<Option<DepositLog>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// 지정 주소의 입금 목록을 최신순으로 읽는다. 소유자가 다르거나 못 읽으면 빈 목록.
pub fn deposits_of(path: &Path, address: &str) -> Vec<Deposit> {
    match read_deposit_log(path) {
        Ok(Some(log)) if log.address.eq_ignore_ascii_case(address) => log.items,
        _ => Vec::new(),
    }
}

/// 입금 1건을 `status = "received"` 내역 항목으로 변환한다(history 파일에는 쓰지 않는다).
pub fn deposit_as_history(d: &Deposit) -> HistoryEntry {
    HistoryEntry {
        ts: d.ts,
        token: d.token.clone(),
        to: d.from.clone(),
        amount: d.amount.clone(),
        status: "received".into(),
        detail: d.tx.clone(),
        ..Default::default()
    }
}

/// 보낸 기록과 입금을 시각 최신순으로 안정 정렬해 합친다.
pub fn merge_received(mut list: Vec<HistoryEntry>, deposits: &[Deposit]) -> Vec<HistoryEntry> {
    list.extend(deposits.iter().map(deposit_as_history));
    list.sort_by_key(|e| std::cmp::Reverse(e.ts));
    list
}

// --- URL 마스킹 ---

/// 에러·로그 문자열의 URL을 `[RPC]`로 치환해 경로·쿼리의 RPC API 키 노출을 막는다.
/// 설정과 무관하게 문자열 내 모든 URL 스킴을 가려 설정 변경·대소문자·ws/wss 변형에도 누수를 방지한다.
pub fn redact_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = input[cursor..].find("://") {
        let sep = cursor + rel;
        if let Some(start) = scheme_start(input, cursor, sep) {
            out.push_str(&input[cursor..start]);
            // 공백·제어문자·구분자(", <, >, `)에서 URL 토큰을 끝낸다.
            // `)`, `,`, `'`는 URL sub-delim이므로 키 누수 방지를 위해 종료자로 쓰지 않는다.
            let token = &input[start..];
            let end = token
                .find(|c: char| {
                    c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '`')
                })
                .unwrap_or(token.len());
            out.push_str("[RPC]");
            cursor = start + end;
        } else {
            // 유효 scheme이 없으면 그대로 두고 뒤를 이어 스캔한다.
            out.push_str(&input[cursor..sep + 3]);
            cursor = sep + 3;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

/// `sep`(:// 위치) 앞에서 RFC 3986 scheme 시작 인덱스를 찾는다(`min` 미만 침범 방지).
fn scheme_start(s: &str, min: usize, sep: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut start = sep;
    while start > min {
        let c = bytes[start - 1];
        if c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.') {
            start -= 1;
        } else {
            break;
        }
    }
    // 최소 1글자이며 첫 글자는 영문자여야 한다.
    if start < sep && bytes[start].is_ascii_alphabetic() {
        Some(start)
    } else {
        None
    }
}

// --- 결제 방식(kind) ---

/// 온체인 송금(기본값).
pub const KIND_TRANSFER: &str = "transfer";
/// x402 오프체인 서명(정산은 페이실리테이터).
pub const KIND_X402: &str = "x402";

/// 하트비트에 `kinds` 필드가 없는 구버전 앱의 기본 지원 방식 목록.
pub fn kinds_legacy() -> Vec<String> {
    vec![KIND_TRANSFER.into(), KIND_X402.into()]
}

/// 현재 빌드가 지원하는 결제 방식 목록(하트비트 광고 및 승인 경로 분기와 일치 유지).
#[allow(dead_code)]
pub fn kinds_supported() -> Vec<String> {
    vec![KIND_TRANSFER.into(), KIND_X402.into()]
}

// --- 요청 파일 제거 ---

/// 요청 파일의 `id`가 일치할 때만 삭제하고 삭제 여부를 반환한다.
/// 읽기→삭제 사이의 TOCTOU로 다른 요청이 지워지지 않도록 먼저 고유 이름으로 원자적 rename한 뒤
/// id를 확인하고, 내 것이 아니면 `hard_link`로 원복한다.
/// 다른 요청을 원복하기 전에 새 요청이 등록되면 새 파일을 보존하며,
/// 원복하지 못한 요청은 대기 측에서 시간 초과로 처리된다.
pub fn remove_request_if_mine(path: &Path, id: &str) -> bool {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let taken = path.with_file_name(format!(".{name}.taking.{}.{n}", std::process::id()));
    if std::fs::rename(path, &taken).is_err() {
        return false; // 이미 제거되었거나 IO 오류로 이동 실패
    }
    let mine = std::fs::read_to_string(&taken)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(|i| i == id))
        .unwrap_or(false);
    if !mine {
        let _ = std::fs::hard_link(&taken, path);
    }
    let _ = std::fs::remove_file(&taken);
    mine
}

// --- 결제 시도 기록 (~/.jigap/approvals/<id>.json) ---
// GUI만 작성하며 요청별 승인 상태(sending → done | failed | unknown)와 결과를 영속화한다.
// 잠금 없는 두 프로세스 간 경합을 줄이는 순서 규약:
//   GUI: 기록을 `sending`으로 먼저 기록 → 요청 파일 존재 확인 → 진행(없으면 롤백)
//   MCP: 시간 초과 시 요청 파일을 먼저 회수 시도 → 기록 확인
// 요청 회수가 정상 완료되면, GUI가 진행한 승인은 이후 기록에서 관측된다.

/// 결제 시도 기록 디렉터리 이름.
pub const APPROVALS_DIR: &str = "approvals";

/// 시도 기록 보관 기간(초, 7일).
pub const APPROVAL_KEEP_SECS: u64 = 7 * 24 * 3600;

/// 승인 처리 시작(GUI). 앱 비정상 종료 등으로 이 상태가 남으면 결과 불명으로 취급한다.
pub const ATTEMPT_SENDING: &str = "sending";
/// 처리 완료(송금 접수 또는 서명 생성 완료).
pub const ATTEMPT_DONE: &str = "done";
/// 미전송 확정 실패(비번 오류·한도·잠금·체인 거절). 요청은 유지되어 재승인 가능하다.
pub const ATTEMPT_FAILED: &str = "failed";
/// 트랜잭션 제출 후 수신 여부 불명(응답 유실·시간 초과). tx 해시가 기록된다.
pub const ATTEMPT_UNKNOWN: &str = "unknown";
/// 자율 승인 조건 미달로 수동 승인에 넘김(미전송 상태, 재승인 가능).
pub const ATTEMPT_HANDED: &str = "handed";

/// 요청 id가 안전한 파일 이름인지 검증한다(경로 탈출 방지).
pub fn attempt_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// 결제 시도 기록 파일 경로. id가 유효하지 않으면 None.
pub fn attempt_path(dir: &Path, id: &str) -> Option<PathBuf> {
    attempt_id_ok(id).then(|| dir.join(APPROVALS_DIR).join(format!("{id}.json")))
}

/// GUI의 요청별 승인 처리 기록. 단일 결과 파일과 달리 id별로 보관되므로 시간 초과 후에도 결말을 읽을 수 있다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AttemptRecord {
    /// 스키마 버전.
    pub v: u32,
    pub id: String,
    /// `ATTEMPT_*` 상태 값.
    pub state: String,
    /// 결제 방식(`transfer` | `x402`).
    pub kind: String,
    pub chain_id: u64,
    pub started: u64,
    pub updated: u64,
    /// 최종 상태(`approved` | `unknown` | `failed`).
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub tx_hash: String,
    #[serde(default)]
    pub detail: String,
    /// x402 서명 페이로드(크레이트 간 타입 분리를 위해 원시 JSON으로 보관).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x402: Option<serde_json::Value>,
}

/// 결제 시도 기록을 읽는다. 없음(`Ok(None)`)과 읽기·파싱 실패(`Err`)를 구분해
/// 손상된 `sending`/`done` 기록이 미시도로 오인되어 재승인·이중 결제되는 것을 막는다.
pub fn read_attempt_at(dir: &Path, id: &str) -> Result<Option<AttemptRecord>, String> {
    let Some(path) = attempt_path(dir, id) else {
        return Ok(None);
    };
    match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// 기존 기록을 기준으로 승인을 다시 시작할 수 있는지 판별한다.
/// 기록 없음·`failed`·`handed`만 허용하며 `sending`/`done`/`unknown`은 중복 결제 방지를 위해 거부한다.
pub fn attempt_allows_retry(prev: Option<&AttemptRecord>) -> bool {
    match prev {
        None => true,
        Some(r) => r.state == ATTEMPT_FAILED || r.state == ATTEMPT_HANDED,
    }
}

/// 승인 대기 시간 초과 후 요청 파일을 회수한 뒤 시도 기록에 따라 취할 동작.
#[allow(dead_code)]
#[derive(Debug, PartialEq)]
pub enum AfterTimeout {
    /// 미전송 확정(미시작·실패·수동 전환).
    NothingSent,
    /// GUI가 아직 처리 중이므로 추가 대기.
    StillSending,
    /// 처리 완료(`done` | `unknown`). 기록의 결과를 반환.
    Finished,
}

#[allow(dead_code)]
pub fn after_timeout(rec: Option<&AttemptRecord>) -> AfterTimeout {
    match rec.map(|r| r.state.as_str()) {
        Some(ATTEMPT_SENDING) => AfterTimeout::StillSending,
        Some(ATTEMPT_DONE) | Some(ATTEMPT_UNKNOWN) => AfterTimeout::Finished,
        Some(ATTEMPT_HANDED) => AfterTimeout::NothingSent,
        // failed·미정의 상태·기록 없음은 미전송으로 처리한다(새 상태 추가 시 여기를 함께 갱신).
        _ => AfterTimeout::NothingSent,
    }
}

// --- 요청 임대 ---
// 대기 중 프로세스가 비정상 종료하면 요청 파일이 남을 수 있다.
// 대기 측은 요청 파일의 mtime을 주기적으로 갱신하고, GUI는 임대가 만료된 요청을 숨기고 승인을 거부한다.
// 절전 복귀 등으로 일시 중단된 요청이 복구될 수 있도록 파일 자체는 삭제하지 않는다.

/// 대기 측(MCP)의 요청 파일 mtime 갱신 주기(초).
#[allow(dead_code)]
pub const LEASE_TOUCH_SECS: u64 = 3;
/// 임대 만료 판정 기준(초). 갱신 주기의 10배로 일시 지연과 종료를 구분한다.
pub const REQUEST_LEASE_SECS: u64 = 30;

/// 요청 임대가 만료되었는지 판별한다(`leased == false`이거나 mtime 조회 실패 시 false).
pub fn lease_lapsed(leased: bool, age: Option<u64>) -> bool {
    leased && age.is_some_and(|a| a > REQUEST_LEASE_SECS)
}

/// 보관 기간이 지난 시도 기록 삭제 가능 여부(mtime 기준).
pub fn attempt_prunable(age_secs: u64) -> bool {
    age_secs > APPROVAL_KEEP_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// id가 일치하는 요청만 삭제하고 다른 요청과 임시 파일은 남기지 않는다.
    #[test]
    fn remove_request_if_mine_leaves_others_alone() {
        let dir = std::env::temp_dir().join(format!("kura-req-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("payment_request.json");
        std::fs::write(&p, r#"{"id":"B","to":"0x1"}"#).unwrap();
        assert!(!remove_request_if_mine(&p, "A"));
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            r#"{"id":"B","to":"0x1"}"#
        );
        assert!(remove_request_if_mine(&p, "B"));
        assert!(!p.exists());
        assert!(!remove_request_if_mine(&p, "B"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn dep(key: &str, ts: u64) -> Deposit {
        Deposit {
            ts,
            token: "USDC".into(),
            from: "0xFrom".into(),
            amount: "2".into(),
            tx: format!("0x{key}"),
            block: ts,
            key: key.into(),
        }
    }

    // 입금과 보낸 기록을 시각순으로 안정 정렬해 합친다.
    #[test]
    fn received_merges_by_time() {
        let sent = |ts: u64, tag: &str| HistoryEntry {
            ts,
            token: "USDC".into(),
            to: "0x0".into(),
            amount: "1".into(),
            status: "sent".into(),
            detail: tag.into(),
            settle_tx: String::new(),
            ..Default::default()
        };
        let out = merge_received(
            vec![sent(9, "a"), sent(5, "b"), sent(1, "c")],
            &[dep("tx", 5)],
        );
        let tags: Vec<_> = out
            .iter()
            .map(|e| (e.status.as_str(), e.detail.as_str()))
            .collect();
        assert_eq!(
            tags,
            [
                ("sent", "a"),
                ("sent", "b"),
                ("received", "0xtx"),
                ("sent", "c")
            ]
        );
        assert_eq!(out[2].to, "0xFrom");
    }

    // 입금 기록 읽기는 없음과 손상을 구분하고 소유자가 다르면 제외한다.
    #[test]
    fn deposit_log_missing_broken_and_foreign() {
        let dir = std::env::temp_dir().join(format!("kura-deplog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deposits-8453.json");
        assert_eq!(read_deposit_log(&path), Ok(None));
        std::fs::write(&path, "{ 반쪽").unwrap();
        assert!(read_deposit_log(&path).is_err());
        assert!(deposits_of(&path, "0xAbc").is_empty());
        let log = DepositLog {
            address: "0xAbC".into(),
            items: vec![dep("k", 1)],
        };
        std::fs::write(&path, serde_json::to_string(&log).unwrap()).unwrap();
        assert_eq!(deposits_of(&path, "0xabc").len(), 1);
        assert!(deposits_of(&path, "0xOther").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 데이터 디렉터리 결합과 ERC-8004 조회 스위치 파싱을 검증한다.
    #[test]
    fn jigap_dir_and_agent_lookup() {
        assert_eq!(
            jigap_dir_in(Path::new("/Users/x")),
            PathBuf::from("/Users/x/.jigap")
        );
        assert!(agent_lookup_in(r#"{"chain_id":8453}"#));
        assert!(agent_lookup_in("{ 깨진 JSON"));
        assert!(agent_lookup_in(r#"{"agent_lookup":true}"#));
        assert!(!agent_lookup_in(r#"{"agent_lookup":false}"#));
        assert!(!agent_lookup_in(
            r#"{"single_usdc":5,"agent_lookup":false}"#
        ));
        assert!(agent_lookup_in(r#"{"agent_lookup":"false"}"#));
        assert!(agent_lookup_for(&SettingsFile::Missing));
        assert!(agent_lookup_for(&SettingsFile::Unreadable));
        assert!(!agent_lookup_for(&SettingsFile::Text(
            r#"{"agent_lookup":false}"#.to_string()
        )));
    }

    // 구버전 HistoryEntry(신규 필드 누락) 호환 역직렬화를 검증한다.
    #[test]
    fn history_entry_roundtrips() {
        let json = r#"{"ts":1780623842,"token":"USDC","to":"0xabc","amount":"1","status":"sent","detail":"0xhash"}"#;
        let e: HistoryEntry = serde_json::from_str(json).unwrap();
        assert_eq!(e.token, "USDC");
        assert_eq!(e.status, "sent");
        assert_eq!(e.ts, 1780623842);
        assert_eq!(e.settle_tx, "");
        let back: HistoryEntry = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back.to, "0xabc");
    }

    // 에러 메시지의 URL(API 키 포함)이 `[RPC]`로 치환되는지 검증한다.
    #[test]
    fn redact_hides_url_api_key() {
        assert_eq!(
            redact_urls("RPC 연결 실패: https://base-sepolia.g.alchemy.com/v2/SUPERSECRETKEY"),
            "RPC 연결 실패: [RPC]",
        );
        let red =
            redact_urls("error sending request for url (https://h/v2/KEY): connection closed");
        assert!(!red.contains("KEY"), "키가 남음: {red}");
        assert!(
            red.contains("[RPC]") && red.contains("connection closed"),
            "형태 깨짐: {red}"
        );
    }

    // 대소문자·sub-delim(콤마)·ws/wss 스킴의 URL 마스킹을 검증한다.
    #[test]
    fn redact_handles_case_subdelims_and_ws() {
        assert_eq!(
            redact_urls("x HTTPS://BASE.g.ALCHEMY.com/v2/KEY y"),
            "x [RPC] y"
        );
        let red = redact_urls("https://rpc.example/rpc?x=a,api_key=SECRET done");
        assert!(!red.contains("SECRET"), "콤마 뒤 키가 남음: {red}");
        assert_eq!(red, "[RPC] done");
        assert_eq!(redact_urls("wss://node/abc end"), "[RPC] end");
    }

    // URL이 아닌 문자열과 빈 scheme은 원문 그대로 유지한다.
    #[test]
    fn redact_leaves_non_urls() {
        assert_eq!(
            redact_urls("주소 파싱 실패: bad input"),
            "주소 파싱 실패: bad input"
        );
        assert_eq!(redact_urls("just :// floating"), "just :// floating");
        assert_eq!(
            redact_urls("잔액 조회 실패: https://x/y 입니다"),
            "잔액 조회 실패: [RPC] 입니다"
        );
    }

    // 다른 필드가 손상되어도 `chain_id`만 읽고 미지원 ID는 정규화하지 않는다.
    #[test]
    fn chain_id_in_reads_only_chain_id() {
        assert_eq!(chain_id_in(r#"{"chain_id":8453}"#), BASE_MAINNET_ID);
        assert_eq!(chain_id_in(r#"{"chain_id":84532}"#), BASE_SEPOLIA_ID);
        assert_eq!(chain_id_in(r#"{"single_usdc":"5"}"#), BASE_SEPOLIA_ID);
        assert_eq!(chain_id_in("{ 깨진 JSON"), BASE_SEPOLIA_ID);
        assert_eq!(chain_id_in(""), BASE_SEPOLIA_ID);
        assert_eq!(chain_id_in(r#"{"chain_id":"8453"}"#), BASE_SEPOLIA_ID);
        assert_eq!(
            chain_id_in(r#"{"single_usdc":5,"chain_id":8453}"#),
            BASE_MAINNET_ID
        );
        assert_eq!(chain_id_in(r#"{"daily_usdc":"20","chain_id":5042002}"#), 5_042_002);
        assert_eq!(chain_id_in(r#"{"chain_id":5042}"#), 5042);
        assert_eq!(chain_id_in(r#"{"chain_id":1}"#), 1);
        assert!(is_legacy_arc_chain(5042));
        assert!(is_legacy_arc_chain(5_042_002));
        assert!(!is_legacy_arc_chain(BASE_MAINNET_ID));
        assert!(!is_legacy_arc_chain(BASE_SEPOLIA_ID));
        assert!(!is_legacy_arc_chain(1));
    }

    // 신규 설치(메인넷), 기존 설치(테스트넷), 읽기 실패(테스트넷) 분기를 검증한다.
    #[test]
    fn chain_id_for_splits_new_legacy_and_broken() {
        assert_eq!(
            chain_id_for(&SettingsFile::Missing, || false),
            BASE_MAINNET_ID
        );
        assert_eq!(
            chain_id_for(&SettingsFile::Missing, || true),
            BASE_SEPOLIA_ID
        );
        assert_eq!(
            chain_id_for(&SettingsFile::Unreadable, || unreachable!()),
            BASE_SEPOLIA_ID
        );
        let text = |s: &str| SettingsFile::Text(s.to_string());
        assert_eq!(
            chain_id_for(&text(r#"{"chain_id":8453}"#), || unreachable!()),
            BASE_MAINNET_ID
        );
        assert_eq!(
            chain_id_for(&text("{ 깨진 JSON"), || unreachable!()),
            BASE_SEPOLIA_ID
        );
    }

    // `rpc_url_in`은 다른 필드 손상을 무시하되 `chain_id`가 미지원·손상이면 지정 RPC를 버린다.
    #[test]
    fn rpc_url_in_reads_only_rpc_url() {
        assert_eq!(
            rpc_url_in(r#"{"rpc_url":"https://example.invalid/v2/KEY"}"#),
            "https://example.invalid/v2/KEY"
        );
        assert_eq!(
            rpc_url_in(r#"{"rpc_url":"  https://x.invalid  "}"#),
            "https://x.invalid"
        );
        assert_eq!(rpc_url_in(r#"{"chain_id":8453}"#), "");
        assert_eq!(rpc_url_in(r#"{"rpc_url":""}"#), "");
        assert_eq!(rpc_url_in("{ 깨진 JSON"), "");
        assert_eq!(rpc_url_in(""), "");
        assert_eq!(rpc_url_in(r#"{"rpc_url":7}"#), "");
        assert_eq!(
            rpc_url_in(
                r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#
            ),
            "http://127.0.0.1:8545"
        );
        let custom = r#""rpc_url":"https://base-mainnet.example/v2/KEY""#;
        assert_eq!(
            rpc_url_in(&format!(r#"{{"chain_id":"8453",{custom}}}"#)),
            ""
        );
        assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":null,{custom}}}"#)), "");
        assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":1,{custom}}}"#)), "");
        assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":5042,{custom}}}"#)), "");
        assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":5042002,{custom}}}"#)), "");
        assert_eq!(rpc_url_in(&format!(r#"{{"chain_id":-1,{custom}}}"#)), "");
        assert_eq!(
            rpc_url_in(&format!(r#"{{"chain_id":84532,"chain_id":8453,{custom}}}"#)),
            ""
        );
        assert_eq!(
            rpc_url_in(&format!(
                r#"{{"chain_id":8453,{custom},"rpc_url":"https://other.invalid"}}"#
            )),
            ""
        );
        assert_eq!(
            rpc_url_in(&format!(r#"{{"chain_id":8453.0,{custom}}}"#)),
            ""
        );
        for id in SUPPORTED_CHAIN_IDS {
            assert_eq!(
                rpc_url_in(&format!(r#"{{"chain_id":{id},{custom}}}"#)),
                "https://base-mainnet.example/v2/KEY"
            );
        }
        assert_eq!(
            rpc_url_in(&format!("{{{custom}}}")),
            "https://base-mainnet.example/v2/KEY"
        );
        assert_eq!(rpc_url_for(&SettingsFile::Missing), "");
        assert_eq!(rpc_url_for(&SettingsFile::Unreadable), "");
        assert_eq!(
            rpc_url_for(&SettingsFile::Text(
                r#"{"rpc_url":"https://x.invalid"}"#.to_string()
            )),
            "https://x.invalid"
        );
    }

    // 불변식: 지정 RPC가 유지된 파일은 반드시 지원 목록 안의 `chain_id`로 해석되어야 한다.
    #[test]
    fn rpc_kept_implies_chain_recognized() {
        let rpc = r#""rpc_url":"https://base-mainnet.example/v2/KEY""#;
        let cases = [
            format!("{{{rpc}}}"),
            format!(r#"{{"chain_id":8453,{rpc}}}"#),
            format!(r#"{{"chain_id":84532,{rpc}}}"#),
            format!(r#"{{"chain_id":5042002,{rpc}}}"#),
            format!(r#"{{"chain_id":5042,{rpc}}}"#),
            format!(r#"{{"chain_id":1,{rpc}}}"#),
            format!(r#"{{"chain_id":"8453",{rpc}}}"#),
            format!(r#"{{"chain_id":null,{rpc}}}"#),
            format!(r#"{{"chain_id":8453.0,{rpc}}}"#),
            format!(r#"{{"chain_id":-8453,{rpc}}}"#),
            format!(r#"{{"chain_id":84532,"chain_id":8453,{rpc}}}"#),
            format!(r#"{{"chain_id":8453,"chain_id":84532,{rpc}}}"#),
            format!(r#"{{"chain_id":8453,{rpc},{rpc}}}"#),
            format!(r#"{{"single_usdc":5,"chain_id":8453,{rpc}}}"#),
            format!(r#"[{{"chain_id":8453,{rpc}}}]"#),
            "{ 깨진 JSON".to_string(),
        ];
        for text in &cases {
            let kept = !rpc_url_in(text).is_empty();
            let chain = chain_id_in(text);
            if kept {
                assert!(
                    SUPPORTED_CHAIN_IDS.contains(&chain),
                    "RPC 는 살았는데 체인은 못 알아봄: {text}"
                );
            }
        }
        assert!(!rpc_url_in(&cases[1]).is_empty());
        assert!(!rpc_url_in(&cases[0]).is_empty());
    }

    // 다른 체인이 강제된 경우 커스텀 RPC 대신 공식 RPC를 선택한다.
    #[test]
    fn pick_rpc_drops_custom_when_env_forces_other_chain() {
        let custom = "https://base-mainnet.example/v2/KEY";
        let default = "https://sepolia.base.org";
        assert_eq!(pick_rpc(custom, false, default), custom);
        assert_eq!(pick_rpc("", false, default), default);
        assert_eq!(pick_rpc("", true, default), default);
        assert_eq!(pick_rpc(custom, true, default), default);
    }

    // Missing·Text·Unreadable(디렉터리 읽기) 분류와 지갑 존재 판별을 검증한다.
    #[test]
    fn settings_file_read_classifies_io() {
        let dir = std::env::temp_dir().join(format!("jigap-policy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(
            SettingsFile::read(&dir.join("settings.json")),
            SettingsFile::Missing
        );
        std::fs::write(dir.join("settings.json"), r#"{"chain_id":8453}"#).unwrap();
        assert_eq!(
            SettingsFile::read(&dir.join("settings.json")),
            SettingsFile::Text(r#"{"chain_id":8453}"#.to_string())
        );
        assert_eq!(SettingsFile::read(&dir), SettingsFile::Unreadable);
        assert!(!wallet_exists_in(&dir));
        std::fs::write(dir.join("wallet.json"), "{}").unwrap();
        assert!(wallet_exists_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // 기본 체인·계정 0은 접미사 없이, 그 외는 체인·계정 접미를 붙인다.
    #[test]
    fn data_file_names_keep_defaults_and_suffix_others() {
        assert_eq!(chain_file_name(BASE_SEPOLIA_ID, "history"), "history.json");
        assert_eq!(
            chain_file_name(BASE_MAINNET_ID, "history"),
            "history-8453.json"
        );
        assert_eq!(account_file_name("history.json", 0), "history.json");
        assert_eq!(
            account_file_name("history-8453.json", 0),
            "history-8453.json"
        );
        assert_eq!(account_file_name("history.json", 2), "history-a2.json");
        assert_eq!(
            account_file_name("history-8453.json", 3),
            "history-8453-a3.json"
        );
        assert_eq!(
            account_file_name(&chain_file_name(BASE_MAINNET_ID, "history"), 2),
            "history-8453-a2.json"
        );
    }

    // 계정 목록이 없는 구버전 파일은 계정 0 하나로 정규화한다.
    #[test]
    fn legacy_wallet_normalizes_to_single_account() {
        let list = normalize_accounts("0xAbc", &[]);
        assert_eq!(
            list,
            vec![Account {
                index: 0,
                address: "0xAbc".into(),
                label: String::new()
            }]
        );
        assert_eq!(pick_active(&list, 0).address, "0xAbc");
        assert_eq!(pick_active(&list, 7).index, 0);
    }

    // 계정 정규화의 정렬·중복 제거·계정 0 주소 우선·활성 폴백을 검증한다.
    #[test]
    fn accounts_sorted_zero_from_address_and_active_fallback() {
        let listed = vec![
            Account {
                index: 2,
                address: "0xTwo".into(),
                label: "AI".into(),
            },
            Account {
                index: 0,
                address: "0xStale".into(),
                label: "나".into(),
            },
            Account {
                index: 1,
                address: "0xOne".into(),
                label: String::new(),
            },
            Account {
                index: 2,
                address: "0xDup".into(),
                label: String::new(),
            },
        ];
        let list = normalize_accounts("0xZero", &listed);
        assert_eq!(
            list.iter().map(|a| a.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(list[0].address, "0xZero");
        assert_eq!(list[0].label, "나");
        assert_eq!(list[2].address, "0xTwo");
        assert_eq!(pick_active(&list, 2).address, "0xTwo");
        assert_eq!(pick_active(&list, 9).index, 0);
    }

    // 시도 기록 상태별 재승인 허용 여부와 시간 초과 후 판정을 검증한다.
    #[test]
    fn attempt_retry_and_timeout_rules() {
        let mk = |state: &str| AttemptRecord {
            v: 1,
            id: "1".into(),
            state: state.into(),
            kind: "transfer".into(),
            chain_id: BASE_MAINNET_ID,
            started: 1,
            updated: 1,
            status: String::new(),
            tx_hash: String::new(),
            detail: String::new(),
            x402: None,
        };
        assert!(attempt_allows_retry(None));
        assert!(attempt_allows_retry(Some(&mk(ATTEMPT_FAILED))));
        assert!(attempt_allows_retry(Some(&mk(ATTEMPT_HANDED))));
        assert_eq!(
            after_timeout(Some(&mk(ATTEMPT_HANDED))),
            AfterTimeout::NothingSent
        );
        for s in [ATTEMPT_SENDING, ATTEMPT_DONE, ATTEMPT_UNKNOWN, "weird"] {
            assert!(
                !attempt_allows_retry(Some(&mk(s))),
                "{s} 는 다시 승인하면 안 된다"
            );
        }
        assert_eq!(after_timeout(None), AfterTimeout::NothingSent);
        assert_eq!(
            after_timeout(Some(&mk(ATTEMPT_FAILED))),
            AfterTimeout::NothingSent
        );
        assert_eq!(
            after_timeout(Some(&mk(ATTEMPT_SENDING))),
            AfterTimeout::StillSending
        );
        assert_eq!(
            after_timeout(Some(&mk(ATTEMPT_DONE))),
            AfterTimeout::Finished
        );
        assert_eq!(
            after_timeout(Some(&mk(ATTEMPT_UNKNOWN))),
            AfterTimeout::Finished
        );
        let r: AttemptRecord = serde_json::from_str(
            r#"{"v":1,"id":"9","state":"sending","kind":"x402","chain_id":1,"started":1,"updated":1}"#,
        )
        .unwrap();
        assert_eq!(r.status, "");
        assert!(r.x402.is_none());
    }

    /// 시도 기록 읽기는 파일 없음과 손상(Err)을 구분한다.
    #[test]
    fn read_attempt_separates_missing_from_broken() {
        let d = std::env::temp_dir().join(format!("kura-attempt-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(d.join(APPROVALS_DIR)).unwrap();
        assert_eq!(read_attempt_at(&d, "1789"), Ok(None));
        std::fs::write(attempt_path(&d, "1789").unwrap(), "{\"v\":1,\"id\":").unwrap();
        assert!(read_attempt_at(&d, "1789").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 비정상 요청 id 거부, 임대 만료 및 보관 기간 경계를 검증한다.
    #[test]
    fn attempt_paths_refuse_odd_ids() {
        let d = Path::new("/h/.jigap");
        assert_eq!(
            attempt_path(d, "1789").unwrap(),
            PathBuf::from("/h/.jigap/approvals/1789.json")
        );
        for bad in ["", "../x", "a/b", "1.json", &"9".repeat(65)] {
            assert!(attempt_path(d, bad).is_none(), "{bad}");
        }
        assert!(
            !lease_lapsed(false, Some(10_000)),
            "옛 MCP 요청엔 임대 규칙이 없다"
        );
        assert!(
            !lease_lapsed(true, None),
            "수정 시각을 못 읽으면 끊겼다고 단정하지 않는다"
        );
        assert!(!lease_lapsed(true, Some(REQUEST_LEASE_SECS)));
        assert!(lease_lapsed(true, Some(REQUEST_LEASE_SECS + 1)));
        assert!(!attempt_prunable(APPROVAL_KEEP_SECS));
        assert!(attempt_prunable(APPROVAL_KEEP_SECS + 1));
    }
}
