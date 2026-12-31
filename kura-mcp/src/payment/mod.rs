// GUI 앱과의 파일 기반 결제 승인 IPC(`~/.kura`).
// 비밀번호·서명·전송·한도 강제는 GUI만 수행하며, 이 모듈은 요청 파일 작성과 결과 대기만 담당한다.
// 한 번에 대기 요청 1건만 허용한다(single-flight).

use crate::erc8004::AgentTrust;
use crate::ts;
use crate::wallet::data_dir;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod delivery;
mod handoff;
mod heartbeat;
mod io;
mod request;
#[cfg(test)]
mod signing_tests;
#[cfg(test)]
mod tests;
mod wait;

#[cfg(test)]
pub(crate) use handoff::remember_nonce;
pub use handoff::take_receipt_sha256;
pub(crate) use handoff::{note_receipt, take_signer as take_request_signer};
pub use heartbeat::{
    app_alive, clear_mcp_heartbeat, ensure_app_alive, supports_headless_auto,
    supports_headless_auto_in, ui_stalled, write_mcp_heartbeat,
};
#[cfg(test)]
pub(crate) use io::record_settlement as record_settlement_with_owner;
pub(crate) use io::{record_settlement_receipt, record_settlement_receipt_in, SettlementRecord};
pub use request::{
    check_project, has_pending, new_id, write_request_agent, write_request_agent_with,
    write_x402_request, write_x402_request_with_options, write_x402_request_with_project,
    ClaimedRequest, X402RequestMeta,
};
pub(crate) use request::write_transfer_request_with;
pub use wait::{await_result, await_result_at};

pub fn record_settlement(
    chain_id: u64,
    nonce: &str,
    tx: &str,
    success: bool,
) -> Result<(), String> {
    io::record_settlement(chain_id, nonce, tx, success, None, None)
}

/// 사용자 승인 대기 타임아웃(GUI 팝업 카운트다운과 동일한 5분).
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

/// 무인 요청 대기 상한. 사람 승인을 기다리지 않으므로 앱의 자율 판정 시간만 덮는다.
pub const HEADLESS_APPROVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// 승인 대기 종료 시 GUI가 이미 전송 중일 때 추가로 대기하는 상한.
/// GUI 전송 단계 타임아웃 합계와 복호화·잔액 조회 시간을 덮으며, 초과 시 미응답이 아닌 `unknown`을 반환한다.
pub const LATE_SEND_WAIT: Duration = Duration::from_secs(150);

/// 에이전트가 GUI에 전달하는 결제 요청(비밀 정보 없음).
#[derive(Serialize, Deserialize, Clone)]
pub struct PaymentRequest {
    pub id: String,
    pub token: String,
    pub to: String,
    pub amount: String,
    pub memo: String,
    pub created: u64,
    /// 결제 방식(`"transfer"` | `"x402"`). 하위 호환을 위해 기본값은 `"transfer"`.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// x402 결제 대상 리소스 URL(transfer일 때는 빈 문자열).
    #[serde(default)]
    pub resource: String,
    /// 요청 생성 시점 활성 체인 ID(GUI가 승인 시 현재 체인과 대조).
    #[serde(default)]
    pub chain_id: u64,
    /// 요청 생성 시점 활성 계정 파생 인덱스와 주소(GUI가 승인 시 대조 후 해당 계정으로 고정).
    #[serde(default)]
    pub account: u32,
    #[serde(default)]
    pub from: String,
    /// ERC-8004 대조 결과(`agent_id`가 전달된 경우에만 설정).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentTrust>,
    /// 요청 임대 갱신 여부. 대기 측이 주기적으로 mtime을 갱신하며,
    /// 프로세스 비정상 종료로 갱신이 멈추면 GUI가 `REQUEST_LEASE_SECS` 후 승인을 차단한다.
    #[serde(default)]
    pub lease: bool,
    #[serde(default)]
    pub result_protocol: u8,
    #[serde(flatten, default)]
    pub taint: kura_shared::TaintEvidence,
    /// 에이전트가 붙인 프로젝트 이름(서명 범위 포함, 없으면 빈 문자열).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    /// 등록 에이전트 키 서명(`KURA_AGENT` 키가 없으면 None).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_sig: Option<kura_shared::AgentSig>,
    /// 참이면 앱은 승인 창 없이 자율 승인만 시도하고, 불가하면 즉시 거절한다(서명 범위 포함).
    #[serde(default, skip_serializing_if = "is_false")]
    pub headless_auto_only: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_kind() -> String {
    crate::policy::KIND_TRANSFER.to_string()
}

/// GUI가 작성하는 승인 처리 결과.
#[derive(Deserialize)]
pub struct PaymentResult {
    pub id: String,
    pub status: String,
    pub tx_hash: String,
    pub detail: String,
    /// x402 승인 시 GUI가 서명한 결제 인가 페이로드(transfer일 때는 None).
    #[serde(default)]
    pub x402: Option<crate::x402::X402Payment>,
}

impl PaymentResult {
    /// 추가 대기까지 초과했으나 GUI가 처리 중일 때 반환할 불명 결과.
    fn still_sending(id: &str, rec: Option<crate::policy::AttemptRecord>) -> Self {
        PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: rec.map(|r| r.tx_hash).unwrap_or_default(),
            detail: ts!(
                "사용자가 승인해 지갑이 결제를 처리하던 중이었는데 끝날 때까지 기다리지 못했습니다. 이미 나갔을 수 있으니 다시 요청하기 전에 사용자에게 알리고 지갑 내역을 확인하십시오.",
                "The user approved and the wallet was still processing the payment when this call stopped waiting. It may have gone through — tell the user and check the wallet history before asking again."
            )
            .into(),
            x402: None,
        }
    }

    /// 시간 초과 시 요청 파일 회수를 확정하지 못했을 때 반환할 불명 결과(이중 결제 방지).
    fn cancel_unconfirmed(id: &str) -> Self {
        PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: String::new(),
            detail: ts!(
                "승인 대기 시간이 지났지만 결제 요청 파일을 회수하지 못했습니다. 지갑 앱에서 뒤늦게 승인·송금될 수 있으니 다시 요청하기 전에 사용자에게 알리고 지갑 내역을 확인하십시오.",
                "Approval timed out, but the pending request file could not be confirmed removed. The wallet app may still approve and send it — tell the user and check wallet history before asking again."
            )
            .into(),
            x402: None,
        }
    }
}

fn request_path() -> Result<PathBuf, String> {
    Ok(crate::policy::PaymentSlot::request_path_in(&data_dir()?))
}

fn heartbeat_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("app_alive.json"))
}

fn mcp_alive_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("mcp_alive.json"))
}

/// 결제 시점 `chain_id`에 해당하는 정산 기록 파일 경로.
fn settlements_path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(crate::policy::chain_file_name(chain_id, "x402_settlements")))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
