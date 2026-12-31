// 결제 승인 IPC 프로토콜 — 요청·결과 스키마, 체인·계정·만료 검증 및 파일 슬롯 입출력.
//
// MCP 서버가 ~/.kura 에 결제 요청 파일을 쓰면, GUI 프로세스가 승인·서명 후 결과 파일을 기록한다.
// 승인 직렬화(`approval`), 생존 감시(`watchdog`), Tauri 커맨드(`commands`)는 하위 모듈에 둔다.

pub(crate) mod agent_gate;
pub(crate) mod agent_view;
mod approval;
mod budget;
mod commands;
mod delivery;
mod headless;
#[cfg(test)]
mod headless_tests;
mod precheck;
pub(crate) mod review;
pub(crate) mod risk;
#[cfg(test)]
mod tests;
mod watchdog;

#[cfg(test)]
pub(crate) use approval::result_from_send;
pub(crate) use approval::{begin_approval, begin_is_transient, finish_approval};
pub(crate) use commands::*;
pub(crate) use watchdog::spawn_watchdog;

use crate::i18n::ts;
use crate::policy::PaymentSlot;
use crate::store::{data_dir, now_secs};
use crate::x402::X402Payment;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// AI 에이전트가 보낸 결제 요청 1건(비밀 정보 미포함).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct PaymentRequest {
    /// 요청 고유 ID.
    pub(crate) id: String,
    /// "USDC" | "ETH".
    pub(crate) token: String,
    /// 받는 주소.
    pub(crate) to: String,
    /// 금액(십진수 문자열).
    pub(crate) amount: String,
    /// 승인 창에 표시할 결제 메모.
    pub(crate) memo: String,
    /// 요청 생성 유닉스 초(카운트다운 및 만료 판정용).
    pub(crate) created: u64,
    /// "transfer"(온체인 송금, 기본) | "x402"(EIP-3009 오프체인 서명).
    #[serde(default = "default_kind")]
    pub(crate) kind: String,
    /// x402 결제 대상 리소스 URL(transfer 이면 빈 문자열).
    #[serde(default)]
    pub(crate) resource: String,
    /// 요청 생성 시점의 체인 ID(0 이면 미각인 하위 호환). 승인 시 현재 활성 체인과 다르면 거부한다.
    #[serde(default)]
    pub(crate) chain_id: u64,
    /// 요청 생성 시점의 활성 계정 인덱스와 주소(`from` 이 비어 있으면 계정 0 요청으로 간주).
    /// 승인 시 현재 활성 계정과 다르면 거부하고 승인 작업 전체를 이 계정으로 고정한다.
    #[serde(default)]
    pub(crate) account: u32,
    #[serde(default)]
    pub(crate) from: String,
    /// ERC-8004 에이전트 대조 결과(에이전트 번호가 포함된 x402 요청에만 설정).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent: Option<AgentTrust>,
    /// MCP 가 대기 중 요청 파일의 수정 시각(임대)을 갱신하는지 여부.
    /// true 인 요청은 갱신이 `REQUEST_LEASE_SECS` 이상 끊기면 비활성으로 간주한다.
    #[serde(default)]
    pub(crate) lease: bool,
    #[serde(default)]
    pub result_protocol: u8,
    /// 외부 응답 출처 추적 검사 증거(kura-shared 공용 계약).
    #[serde(flatten, default)]
    pub(crate) taint: crate::policy::TaintEvidence,
    /// 에이전트가 붙인 프로젝트 이름(서명 범위 포함, 없으면 빈 문자열).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) project: String,
    /// 등록 에이전트 키 서명. 없으면 키 없는 연결로 취급한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent_sig: Option<crate::policy::AgentSig>,
    /// 격리 워커가 사람 승인 창 없이 자율 경로로만 처리하라고 서명한 요청(서명 범위 포함).
    #[serde(default)]
    pub(crate) headless_auto_only: bool,
}

/// MCP 가 온체인 ERC-8004 레지스트리에서 대조한 사실(`kura-mcp` 의 `erc8004::AgentTrust` 와 JSON 계약 공유).
/// `wallet_check` = match | differs | unset | unknown, `domain_check` = match | differs | unknown.
/// 무허가 레지스트리이므로 안전 판정이 아닌 일치·불일치·미확인 사실만 전달한다.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub(crate) struct AgentTrust {
    pub(crate) agent_id: u64,
    pub(crate) chain_id: u64,
    pub(crate) registered: bool,
    pub(crate) wallet: String,
    pub(crate) wallet_check: String,
    pub(crate) uri_domain: String,
    pub(crate) resource_domain: String,
    pub(crate) domain_check: String,
    /// `None` 은 조회 불가(0 과 구분).
    pub(crate) feedback_clients: Option<u32>,
}

fn default_kind() -> String {
    crate::policy::KIND_TRANSFER.to_string()
}

/// 에이전트 신원 주장이 온체인 정보와 모순되는지 판별한다.
/// 모순이 있으면 자율 승인을 차단해 사용자가 승인 창에서 경고를 직접 확인하도록 돌린다(`None` 은 통과).
pub(crate) fn agent_contradicts(agent: Option<&AgentTrust>) -> bool {
    match agent {
        None => false,
        Some(a) => !a.registered || a.wallet_check == "differs" || a.domain_check == "differs",
    }
}

/// 요청에 각인된 체인이 현재 활성 체인과 일치하는지 검증한다(`chain_id == 0` 은 하위 호환으로 통과).
pub(crate) fn ensure_request_chain(req: &PaymentRequest) -> Result<(), String> {
    if req.chain_id != 0 && req.chain_id != crate::chain::active_chain().chain_id {
        return Err(
            ts!("결제 요청이 만들어진 네트워크와 현재 네트워크가 다릅니다 — 네트워크를 확인하고 다시 요청하십시오.", "This request was made on a different network than the one you're on now — check the network and ask again.")
                .into(),
        );
    }
    Ok(())
}

/// 요청에 각인된 계정이 현재 활성 계정과 일치하는지 검증한다(승인·자율 경로 공용).
pub(crate) fn ensure_request_account(req: &PaymentRequest) -> Result<(), String> {
    if req.from.is_empty() {
        // 미각인 요청(구버전 MCP)은 계정 0 기준이므로 현재 활성이 계정 0 일 때만 허용한다.
        if let Ok(w) = crate::wallet::read_encrypted() {
            if w.active_account().index != 0 {
                return Err(ts!(
                    "이 결제 요청에는 계정 정보가 없습니다(옛 AI 연결). 계정 1로 바꾸거나, AI 연결을 다시 한 뒤 요청하십시오.",
                    "This request carries no account (an older AI connection made it). Switch to Account 1, or reconnect the AI and ask again."
                )
                .into());
            }
        }
        return Ok(());
    }
    let active = crate::wallet::active_account()?;
    if active.index != req.account || !active.address.eq_ignore_ascii_case(&req.from) {
        return Err(ts!(
            "결제 요청이 만들어진 계정과 지금 계정이 다릅니다 — 계정을 확인하고 다시 요청하십시오.",
            "This request was made for a different account than the one that's active now — check the account and ask again."
        )
        .into());
    }
    Ok(())
}

/// 승인 작업을 고정할 계정 인덱스(미각인 요청은 계정 0).
pub(crate) fn request_account_index(req: &PaymentRequest) -> u32 {
    if req.from.is_empty() {
        0
    } else {
        req.account
    }
}

/// 결제 요청 처리 결과(GUI 기록, MCP 읽기).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct PaymentResult {
    pub(crate) id: String,
    /// "approved" | "rejected" | "failed" | "unknown".
    pub(crate) status: String,
    /// transfer 승인·불명 시 tx 해시, 그 외 빈 문자열.
    pub(crate) tx_hash: String,
    /// rejected/failed/unknown 사유.
    pub(crate) detail: String,
    /// x402 승인 시 서명된 결제 인가 페이로드.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) x402: Option<X402Payment>,
}

fn heartbeat_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("app_alive.json"))
}

fn acquire_slot() -> Result<PaymentSlot, String> {
    PaymentSlot::acquire_timeout(&data_dir()?, std::time::Duration::from_millis(150))
        .map_err(|e| e.to_string())
}

fn read_locked(slot: &PaymentSlot) -> Option<PaymentRequest> {
    let raw = slot.read_raw().ok()??;
    if !raw.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str::<PaymentRequest>(&raw)
        .ok()
        .filter(|r| !r.id.is_empty())
}

#[cfg(test)]
pub(crate) fn read_request() -> Option<PaymentRequest> {
    read_locked(&acquire_slot().ok()?)
}

/// MCP 승인 대기 제한 시간(초, `kura-mcp` 의 `APPROVAL_TIMEOUT` 과 동일).
const APPROVAL_WINDOW_SECS: u64 = 300;
/// GUI 가 MCP 보다 먼저 요청을 포기하지 않도록 두는 만료 유예(초).
const STALE_GRACE_SECS: u64 = 60;

/// 만료됐거나 벽시계 역전으로 유예 이상 미래인 요청인지 판별한다.
/// MCP 비정상 종료로 남은 고아 파일이나 미래 시각 파일이 팝오버를 영구 고정하는 것을 막는다.
fn is_stale(req: &PaymentRequest) -> bool {
    let now = now_secs();
    if req.created > now.saturating_add(STALE_GRACE_SECS) {
        return true;
    }
    now.saturating_sub(req.created) > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS
}

/// 요청의 남은 승인 시간(초, 프론트 카운트다운과 동일한 5분 기준).
fn secs_left(req: &PaymentRequest, now: u64) -> u64 {
    APPROVAL_WINDOW_SECS.saturating_sub(now.saturating_sub(req.created))
}

/// 현재 유효한 대기 결제 요청을 반환한다. 팝오버 고정(tray)과 승인 모달이 같은 단일 기준을 쓴다.
pub(crate) fn live_request() -> Option<PaymentRequest> {
    live_locked(&acquire_slot().ok()?)
}

pub(crate) fn pending_for_approval(id: &str) -> Result<PaymentRequest, String> {
    let req = live_request()
        .filter(|r| r.id == id && secs_left(r, now_secs()) > 0)
        .ok_or("REVIEW_CHANGED")?;
    ensure_request_chain(&req)
        .and_then(|_| ensure_request_account(&req))
        .map_err(|_| "REVIEW_CHANGED")?;
    Ok(req)
}

/// 사람 승인·검토 Tauri 커맨드 전용 대기 요청 조회. 무인 요청(`headless_auto_only`)은 거부한다.
pub(crate) fn visible_pending_for_approval(id: &str) -> Result<PaymentRequest, String> {
    let req = visible_request()
        .filter(|r| r.id == id && secs_left(r, now_secs()) > 0)
        .ok_or("REVIEW_CHANGED")?;
    ensure_request_chain(&req)
        .and_then(|_| ensure_request_account(&req))
        .map_err(|_| "REVIEW_CHANGED")?;
    Ok(req)
}

pub(crate) fn ensure_current(req: &PaymentRequest) -> Result<(), String> {
    let current = pending_for_approval(&req.id)?;
    if !review::same_pending(req, &current) {
        return Err("REVIEW_CHANGED".into());
    }
    Ok(())
}

fn live_locked(slot: &PaymentSlot) -> Option<PaymentRequest> {
    read_locked(slot).filter(|r| !is_stale(r) && !lease_lapsed(slot, r))
}

/// 임대 갱신(`lease = true`)이 끊긴 요청인지 판별한다.
/// 절전 복귀 등으로 갱신이 재개될 수 있으므로 여기서 파일을 삭제하지 않고 표시·승인만 차단한다.
fn lease_lapsed(slot: &PaymentSlot, req: &PaymentRequest) -> bool {
    let age = fs::metadata(slot.request_path())
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs());
    // 임대 요청은 파일이 사라져 갱신 시각을 확인할 수 없어도 승인을 막는다.
    req.lease && (age.is_none() || crate::policy::lease_lapsed(true, age))
}

/// 사람에게 보일 대기 요청(무인 요청 제외). 창 표시·고정은 이 기준을 쓴다.
pub(crate) fn visible_request() -> Option<PaymentRequest> {
    headless::visible(live_request())
}

/// 유효한 승인 대기 요청 존재 여부(프론트 신호 대신 백엔드 상태에서 직접 파생해 경합을 차단).
pub(crate) fn has_pending() -> bool {
    live_request().is_some()
}
