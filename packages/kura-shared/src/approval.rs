// 결제 방식·요청 파일 제거·결제 시도 기록(~/.jigap/approvals/<id>.json)·요청 임대 규약.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
pub fn kinds_supported() -> Vec<String> {
    vec![KIND_TRANSFER.into(), KIND_X402.into()]
}

// --- 요청 파일 제거 ---

/// 요청 파일 회수 결과.
/// 호출자는 `confirmed_gone()`이 참일 때만 해당 요청이 더 이상 승인될 수 없다고 판단해야 한다.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// 지정한 `id`의 요청 파일을 정상 회수(삭제)했다.
    Removed,
    /// 요청 파일이 이미 존재하지 않는다(`NotFound`).
    Absent,
    /// 다른 유효한 `id`의 요청 파일이 들어 있어 원복을 시도하고 삭제하지 않았다.
    OtherRequest,
    /// 파일 이동·읽기·파싱 실패로 요청이 실제로 제거되었는지 확정하지 못했다.
    IoError,
}

impl RemoveOutcome {
    /// 내 요청이 슬롯에서 사라졌음이 확정되었는지 반환한다.
    pub fn confirmed_gone(self) -> bool {
        matches!(self, Self::Removed | Self::Absent | Self::OtherRequest)
    }
}

/// 요청 파일의 `id`가 일치할 때만 삭제하고 회수 결과를 구분해 반환한다.
/// 읽기→삭제 사이의 TOCTOU로 다른 요청이 지워지지 않도록 먼저 고유 이름으로 원자적 rename한 뒤
/// id를 확인하고, 내 것이 아니면 `hard_link`로 원복한다.
/// 다른 요청을 원복하기 전에 새 요청이 등록되면 새 파일을 보존하며,
/// 원복하지 못한 요청은 대기 측에서 시간 초과로 처리된다.
pub fn remove_request_if_mine(path: &Path, id: &str) -> RemoveOutcome {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let taken = path.with_file_name(format!(".{name}.taking.{}.{n}", std::process::id()));
    if let Err(e) = std::fs::rename(path, &taken) {
        return if e.kind() == std::io::ErrorKind::NotFound {
            RemoveOutcome::Absent
        } else {
            RemoveOutcome::IoError
        };
    }
    let parsed_id = std::fs::read_to_string(&taken)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(str::to_owned));
    let outcome = match parsed_id.as_deref() {
        Some(found) if found == id => RemoveOutcome::Removed,
        Some(_) => {
            let _ = std::fs::hard_link(&taken, path);
            RemoveOutcome::OtherRequest
        }
        None => {
            let _ = std::fs::hard_link(&taken, path);
            RemoveOutcome::IoError
        }
    };
    let _ = std::fs::remove_file(&taken);
    outcome
}

// --- 결제 시도 기록 (~/.jigap/approvals/<id>.json) ---
// GUI만 작성하며 요청별 승인 상태(sending → done | failed | unknown)와 결과를 영속화한다.
// 잠금 없는 두 프로세스 간 경합을 닫는 순서 규약:
//   GUI: 기록을 `sending`으로 먼저 기록 → 요청 파일 존재 확인 → 진행(없으면 롤백)
//   MCP: 시간 초과 시 요청 파일을 먼저 회수 → `confirmed_gone()` 확인 → 기록 확인
// 회수가 확인(`Removed`/`Absent`/`OtherRequest`)된 뒤에만 시도 기록의 미진행을 미전송으로 해석하며,
// `IoError`로 회수를 확정하지 못하면 `unknown`으로 처리해 이중 결제를 막는다.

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
#[derive(Debug, PartialEq)]
pub enum AfterTimeout {
    /// 미전송 확정(미시작·실패·수동 전환).
    NothingSent,
    /// GUI가 아직 처리 중이므로 추가 대기.
    StillSending,
    /// 처리 완료(`done` | `unknown`). 기록의 결과를 반환.
    Finished,
}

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
