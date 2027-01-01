// MCP(main.rs)와 CLI(bin/kura)가 공유하는 결제·x402 실행 흐름.
// 리다이렉트 차단·single-flight·정산 게이팅·승인 대기 등 보안 경로를 한 곳에 유지한다.
// 비밀번호는 다루지 않으며, 서명·전송·한도·긴급잠금은 GUI 앱이 파일 IPC로 수행한다.

use crate::{payment, ts};

mod deliver;
mod outcome;
mod probe;
#[cfg(test)]
mod tests;
mod transfer;
mod x402;

pub use outcome::{X402Outcome, X402Result, PAYMENT_CONFIRMED, PAYMENT_NONE, PAYMENT_UNKNOWN};
pub use transfer::{run_payment, run_payment_with, PayOutcome};
pub use x402::{run_x402, run_x402_with};

/// 서명을 판매자에게 보내기 직전에 남길 실행 표식. 그 뒤 프로세스가 끊겨도 결제 가능성을 잃지 않게 한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitMark {
    pub dir: std::path::PathBuf,
    pub start: crate::policy::worker::WorkerRunStart,
}

/// `x402_fetch` 부가 선택지.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct X402Options {
    /// 여러 결제를 한 작업으로 묶는 프로젝트 이름(빈 문자열은 없음).
    pub project: String,
    /// 참이면 캐시를 건너뛰고 새로 산다(새 응답은 다시 저장한다).
    pub fresh: bool,
    /// 건당 가격 상한(USDC 최소 단위). 견적이 넘으면 앱에 묻지 않고 `SkippedPrice`로 끝낸다.
    pub max_price_micro_usdc: Option<u64>,
    /// 참이면 승인 창을 띄우지 않고 앱의 자율 승인만 시도한다(앱을 깨우지도 않는다).
    pub headless_auto_only: bool,
    /// `KURA_AGENT` 대신 쓸 에이전트 id. 지정하면 그 키가 없을 때 요청을 보내지 않는다.
    pub agent_id_override: Option<String>,
    /// 참이면 첫 주소와 모든 리다이렉트·결제 대상을 공개 HTTPS로만 허용한다.
    pub require_public_https: bool,
    /// 지정하면 서명을 보내기 전에 기록하고, 기록하지 못하면 보내지 않는다.
    pub submit_mark: Option<SubmitMark>,
}

/// 승인 불가 사유 안내 메시지를 반환한다.
/// GUI는 지갑 미생성·평문 상태에서는 하트비트를 기록하지 않으므로,
/// WebView 무응답(`ui_stalled`), 지갑 상태(`none`/`legacy`), 앱 미실행을 구분해 안내한다.
fn app_unavailable() -> String {
    // 프로세스는 살아 있으나 WebView가 무응답인 경우.
    if payment::ui_stalled() {
        return ts!(
            "지갑 앱 화면이 응답하지 않습니다. 앱을 완전히 종료했다 다시 켠 뒤 시도하십시오.",
            "The wallet app's window isn't responding. Quit the app completely, open it again, then try."
        )
        .to_string();
    }
    match crate::wallet::wallet_status().map(|s| s.state) {
        Ok(s) if s == "none" => ts!(
            "지갑을 아직 만들지 않았습니다. 지갑 앱에서 지갑을 만든 뒤 다시 시도하십시오.",
            "The wallet hasn't been created yet. Create one in the wallet app, then try again."
        )
        .to_string(),
        Ok(s) if s == "legacy" => ts!(
            "지갑에 비밀번호가 아직 없습니다. 지갑 앱에서 비밀번호 설정을 끝낸 뒤 다시 시도하십시오.",
            "The wallet isn't password-protected yet. Finish setting a password in the wallet app, then try again."
        )
        .to_string(),
        // 지갑 파일이 있거나 상태를 읽지 못한 경우 앱 실행을 안내한다.
        _ => ts!(
            "지갑 앱이 실행 중이 아닙니다. 앱을 켠 뒤 다시 시도하십시오.",
            "The wallet app isn't running. Open it and try again."
        )
        .to_string(),
    }
}

/// 모델에 직접 전달할 레지스트리 응답과 오류를 모두 추적한다.
pub async fn lookup_agent(id: u64) -> Result<crate::erc8004::AgentRecord, String> {
    let rpc = crate::wallet::effective_rpc();
    crate::taint::track_rpc(&rpc, crate::erc8004::lookup(id).await)
}

/// 결제 요청에서 이미 정한 수취인·출처와 등록 정보를 대조한다.
async fn check_agent(
    id: u64,
    pay_to: &str,
    resource: Option<&reqwest::Url>,
) -> Result<crate::erc8004::AgentTrust, String> {
    let rpc = crate::wallet::effective_rpc();
    let record =
        crate::taint::track_agent_check(&rpc, crate::erc8004::lookup(id).await, pay_to, resource)?;
    Ok(crate::erc8004::trust_from(
        &record,
        pay_to,
        resource.map_or("", reqwest::Url::as_str),
    ))
}
