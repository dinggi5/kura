// 결제 방식·요청 파일 제거·결제 시도 기록(~/.jigap/approvals/<id>.json)·요청 임대 규약.

use crate::PaymentSlot;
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
    /// 다른 요청이므로 파일을 그대로 두었다.
    OtherRequest,
    /// 잠금·읽기·파싱·삭제 실패로 회수를 확인하지 못했다.
    IoError,
}

impl RemoveOutcome {
    /// 내 요청이 슬롯에서 사라졌음이 확정되었는지 반환한다.
    pub fn confirmed_gone(self) -> bool {
        matches!(self, Self::Removed | Self::Absent | Self::OtherRequest)
    }
}

/// 다른 요청이 일시적으로 사라지면 그 사이에 새 요청이 등록될 수 있다.
pub fn remove_request_if_mine(path: &Path, id: &str) -> RemoveOutcome {
    let Some(dir) = path.parent() else {
        return RemoveOutcome::IoError;
    };
    match PaymentSlot::acquire(dir) {
        Ok(slot) if slot.request_path() == path => slot.remove_if_mine(id),
        _ => RemoveOutcome::IoError,
    }
}

// --- 결제 시도 기록 (~/.jigap/approvals/<id>.json) ---
// GUI만 작성하며 요청별 승인 상태(sending → done | failed | unknown)와 결과를 영속화한다.
// 승인 시작과 회수가 겹쳐도 미전송으로 오인하지 않도록 순서를 지킨다.
//   GUI: 기록을 `sending`으로 먼저 기록 → 요청 파일 존재 확인 → 진행(없으면 롤백)
//   MCP: 시간 초과 시 요청 파일을 먼저 회수 → `confirmed_gone()` 확인 → 기록 확인
// 회수가 확인(`Removed`/`Absent`/`OtherRequest`)된 뒤에만 시도 기록의 미진행을 미전송으로 해석하며,
// `IoError`로 회수를 확정하지 못하면 `unknown`으로 처리해 이중 결제를 막는다.

/// 결제 시도 기록 디렉터리 이름.
pub const APPROVALS_DIR: &str = "approvals";
pub const ATTEMPT_VERSION: u32 = 1;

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

pub fn result_file_path(dir: &Path, id: &str) -> Option<PathBuf> {
    attempt_id_ok(id).then(|| dir.join("results").join(format!("{id}.json")))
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
    /// 최종 상태(`approved` | `rejected` | `unknown` | `failed`).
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

#[derive(Debug, PartialEq)]
pub enum AttemptRead {
    Missing,
    Found(Box<AttemptRecord>),
    Broken,
}

pub fn read_attempt_at(dir: &Path, id: &str) -> AttemptRead {
    match read_attempt_result_at(dir, id) {
        Ok(None) => AttemptRead::Missing,
        Ok(Some(rec)) => AttemptRead::Found(Box::new(rec)),
        Err(_) => AttemptRead::Broken,
    }
}

/// 기존 호출자가 읽기 오류와 기록 부재를 구분할 수 있도록 오류 내용을 보존한다.
pub fn read_attempt_result_at(dir: &Path, id: &str) -> Result<Option<AttemptRecord>, String> {
    let Some(path) = attempt_path(dir, id) else {
        return Ok(None);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !text.trim_start().starts_with('{') {
        return Err("결제 시도 기록이 JSON 객체가 아닙니다".into());
    }
    let mut rec: AttemptRecord = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if rec.v != ATTEMPT_VERSION || rec.id != id {
        return Err("결제 시도 기록의 버전이나 요청 ID가 일치하지 않습니다".into());
    }
    // 기존 대기자가 불명 기록의 status만 보고 승인으로 오인하지 않도록 한다.
    if rec.state == ATTEMPT_UNKNOWN && rec.status != "unknown" {
        rec.status = "unknown".into();
    }
    Ok(Some(rec))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptStatus {
    Sending,
    RetryableFailure,
    Handed,
    Approved,
    Rejected,
    Failed,
    Unknown,
}

pub fn attempt_status_for_wait(rec: &AttemptRecord) -> AttemptStatus {
    use AttemptStatus::*;
    if rec.v != ATTEMPT_VERSION {
        return Unknown;
    }
    match (rec.state.as_str(), rec.status.as_str()) {
        (ATTEMPT_DONE, "approved") => Approved,
        (ATTEMPT_DONE, "rejected") => Rejected,
        (ATTEMPT_DONE, "failed") => Failed,
        (ATTEMPT_UNKNOWN, _) => Unknown,
        (ATTEMPT_SENDING, _) => Sending,
        (ATTEMPT_FAILED, _) => RetryableFailure,
        (ATTEMPT_HANDED, _) => Handed,
        _ => Unknown,
    }
}

/// 기존 기록을 기준으로 승인을 다시 시작할 수 있는지 판별한다.
/// 기록 없음·`failed`·`handed`만 허용하며 `sending`/`done`/`unknown`은 중복 결제 방지를 위해 거부한다.
pub fn attempt_allows_retry(prev: Option<&AttemptRecord>) -> bool {
    matches!(
        prev.map(attempt_status_for_wait),
        None | Some(AttemptStatus::RetryableFailure | AttemptStatus::Handed)
    )
}

/// 승인 대기 시간 초과 후 요청 파일을 회수한 뒤 시도 기록에 따라 취할 동작.
#[derive(Debug, PartialEq)]
pub enum AfterTimeout {
    /// 미전송 확정(미시작·실패·수동 전환).
    NothingSent,
    /// 처리 중이거나 결과를 신뢰할 수 없어 추가 대기.
    StillSending,
    /// 처리 완료(`done` | `unknown`). 기록의 결과를 반환.
    Finished,
}

pub fn after_timeout(rec: Option<&AttemptRecord>) -> AfterTimeout {
    use AttemptStatus::*;
    let Some(rec) = rec else {
        return AfterTimeout::NothingSent;
    };
    match attempt_status_for_wait(rec) {
        RetryableFailure | Handed => AfterTimeout::NothingSent,
        Approved | Rejected | Failed => AfterTimeout::Finished,
        Unknown if rec.v == ATTEMPT_VERSION && rec.state == ATTEMPT_UNKNOWN => {
            AfterTimeout::Finished
        }
        // 기존 대기자는 Finished에서 status를 그대로 쓰므로 검증되지 않은 값은 불명으로 끝낸다.
        Sending | Unknown => AfterTimeout::StillSending,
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
