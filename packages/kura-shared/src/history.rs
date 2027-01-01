// 거래 내역·입금 기록 데이터 형식 및 에러 문자열 URL 마스킹 규칙.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// --- 거래 내역 ---

/// 송금 시도 1건의 감사 로그(GUI가 기록, MCP·CLI가 읽기). 하위 호환을 위해 신규 필드는 `#[serde(default)]`를 붙인다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct HistoryEntry {
    /// 유닉스 초.
    pub ts: u64,
    /// "ETH" | "USDC" 또는 홈에 등록한 토큰의 기호.
    pub token: String,
    /// 등록 토큰의 계약 주소(소문자). ETH·USDC는 빈 문자열.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token_address: String,
    /// 받는 주소(입금 항목에서는 보낸 주소).
    pub to: String,
    /// 십진수 금액 문자열.
    pub amount: String,
    /// `sent`는 송금 제출, `received`는 입금, `unknown`은 제출 결과 미확인이다.
    /// `blocked`와 `failed`는 차단과 실패, `reverted`는 온체인 실행 실패다.
    /// x402는 `signed`로 시작한다. 판매자가 성공을 보고하면 `settled`, 실패를 보고하면 `settle_failed`로 바뀐다.
    /// 온체인에서 인가 사용을 확인하면 `settled`, 취소는 `canceled`, 미사용 만료는 `expired`로 확정한다.
    pub status: String,
    /// `signed`·`settled`·`settle_failed`·`canceled`·`expired`는 인가 nonce,
    /// `blocked`·`failed`는 사유, 나머지는 거래 해시다.
    pub detail: String,
    /// x402 정산 해시. 확인 전에는 판매자 보고값이며, 해시를 모르면 비워 둔다.
    #[serde(default)]
    pub settle_tx: String,
    /// 항목 고유 ID. 같은 초·금액·사유인 두 기록이 아카이브 중복 검사에서 합쳐지지 않게 구분한다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// 보낸 계정 주소(소유자 식별). 시드 교체 후 다른 지갑 기록이 섞이지 않도록 항목마다 기록한다.
    /// 구버전 기록(빈 값)은 소유자 필터를 통과한다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// 온체인에서 결과를 확인했을 때만 참이다. 판매자 보고만으로는 `settled`여도 거짓이다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// 한도를 예약한 UTC 일 번호. 온체인 미반영 확정 시 이 날의 사용액만 환불한다.
    /// 0(구버전·예약 없음)이면 기록 시각 기준으로 추정한다.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub reserved_day: u64,
    /// 구버전 사용액을 소유자별 예약에서 환불하지 않도록 예약한 루트 주소를 구분한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_owner: Option<String>,
    /// x402 결제 대상의 정규화된 판매자 origin(`scheme://host[:port]`). 직접 송금·구버전은 빈 문자열.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// x402 결제 대상(origin + path)의 도메인 분리 해시(64자리 소문자 hex). 쿼리·인증정보 미포함.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_hash: String,
    /// 요청에 서명한 등록 에이전트 id(키 없는 연결·직접 송금은 빈 문자열).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// 에이전트가 붙인 프로젝트 이름.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    /// 이 결제를 덮은 위임장 판 id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mandate: String,
    /// 에이전트 키로 서명된 조달 영수증(`ReceiptBody`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<crate::SignedNote>,
    /// 세션 자율 승인으로 예약한 결제. 환불·복구 시 자율 일일 사용액에도 반영한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// 온체인 금고 작업 종류("vault_create" | "vault_deposit" | "vault_pull" | "vault_policy" | "vault_pause" | "vault_unpause" | "vault_withdraw"). 일반 송금·x402·입금은 빈 문자열.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vault_action: String,
    /// 온체인 금고 컨트랙트 주소(금고 작업 시 상대·표시·내보내기 정본).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vault_address: String,
}

/// 금고에서 지갑으로 돈이 들어오는 작업(충전·회수)인지 판별한다.
pub fn is_vault_inflow_action(action: &str) -> bool {
    matches!(action, "vault_pull" | "vault_withdraw")
}

fn is_tx_hash(s: &str) -> bool {
    let s = s.trim();
    s.len() == 66 && s.starts_with("0x") && s.bytes().skip(2).all(|b| b.is_ascii_hexdigit())
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// 항목이 `owner` 소유인지 판별한다(항목의 `from` 또는 `owner`가 비어 있으면 참, 화면 표시용).
pub fn history_owned_by(e: &HistoryEntry, owner: &str) -> bool {
    e.from.is_empty() || owner.is_empty() || e.from.eq_ignore_ascii_case(owner)
}

/// 보안 판정용 엄격한 소유자 검증(빈 문자열 와일드카드 금지).
/// `sender`와 `root_owner`가 모두 비어 있지 않아야 하며, 항목에 존재하는 소유자 필드가 정확히 일치해야 한다.
pub fn history_strictly_owned_by(e: &HistoryEntry, sender: &str, root_owner: &str) -> bool {
    if sender.is_empty() || root_owner.is_empty() {
        return false;
    }
    if e.from.is_empty() && e.spend_owner.is_none() {
        return false;
    }
    if let Some(ref so) = e.spend_owner {
        if !so.eq_ignore_ascii_case(root_owner) {
            return false;
        }
    }
    if !e.from.is_empty() && !e.from.eq_ignore_ascii_case(sender) {
        return false;
    }
    true
}

/// 연타·금액 변조·판매자 주소 고정 등 보안 검사에 포함할 유효 결제 상태인지 판별한다.
pub fn is_active_payment_status(status: &str) -> bool {
    matches!(
        status,
        "sent" | "signed" | "settled" | "unknown" | "settle_failed"
    )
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
/// 금고 충전·회수는 같은 tx 가 입금 스캔에도 잡히므로 금고 기록 쪽만 남긴다.
pub fn merge_received(mut list: Vec<HistoryEntry>, deposits: &[Deposit]) -> Vec<HistoryEntry> {
    let vault_txs: std::collections::HashSet<String> = list
        .iter()
        .filter(|e| {
            is_vault_inflow_action(&e.vault_action)
                && matches!(e.status.as_str(), "sent" | "unknown")
                && is_tx_hash(&e.detail)
        })
        .map(|e| e.detail.trim().to_ascii_lowercase())
        .collect();
    list.extend(
        deposits
            .iter()
            .filter(|d| d.tx.is_empty() || !vault_txs.contains(&d.tx.trim().to_ascii_lowercase()))
            .map(deposit_as_history),
    );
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
