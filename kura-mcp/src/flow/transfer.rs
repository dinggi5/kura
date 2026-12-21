// 온체인 송금 승인 흐름(토큰 검증·ERC-8004 대조·GUI 승인 요청 및 대기).

use crate::erc8004::{self, AgentTrust};
use crate::{payment, ts};

use super::app_unavailable;

/// 온체인 송금 승인 요청 결과.
pub struct PayOutcome {
    /// approved | rejected | failed | unknown.
    pub status: String,
    pub tx_hash: String,
    pub detail: String,
    /// 트랜잭션 해시가 있을 때의 익스플로러 URL(없으면 빈 문자열).
    pub explorer: String,
    /// ERC-8004 대조 결과(`agent_id` 지정 시).
    pub agent: Option<AgentTrust>,
    /// 에이전트 조회 미수행·실패 사유(없으면 빈 문자열).
    pub agent_note: String,
}

/// 온체인 송금 승인을 요청한다(토큰 검증 → 앱 생존·single-flight 확인 → 요청 파일 작성 → 대기).
/// `Err`는 요청 불가·시간 초과, `Ok`는 승인·거부·실패·불명 응답.
/// `on_pending`은 요청 파일 작성 직후 대기 진입 시점에 한 번 호출된다.
pub async fn run_payment(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent_id: Option<u64>,
    on_pending: impl FnOnce(),
) -> Result<PayOutcome, String> {
    run_payment_with(token, to, amount, memo, agent_id, "", on_pending).await
}

/// 프로젝트 이름을 각인하는 송금 승인 요청.
pub async fn run_payment_with(
    token: &str,
    to: &str,
    amount: &str,
    memo: &str,
    agent_id: Option<u64>,
    project: &str,
    on_pending: impl FnOnce(),
) -> Result<PayOutcome, String> {
    let token = token.trim().to_uppercase();
    if token != "USDC" && token != "ETH" {
        return Err(ts!(
            "token은 USDC 또는 ETH 여야 합니다.",
            "token must be either USDC or ETH"
        )
        .into());
    }
    // 앱이 꺼져 있으면 번들에서 깨운 뒤 확인한다.
    if !payment::ensure_app_alive().await {
        return Err(app_unavailable());
    }
    // single-flight: 이미 대기 중인 요청이 있으면 거절한다.
    if payment::has_pending() {
        return Err(ts!(
            "승인 대기 중인 결제가 있습니다. 먼저 처리한 뒤 다시 요청하십시오.",
            "A payment is already waiting for approval. Let the user handle it, then ask again."
        )
        .into());
    }

    // ERC-8004 대조(`agent_id` 지정 시). 직접 송금은 요청 URL이 없어 지갑 주소만 대조한다.
    // 일치 자체는 무허가 등록이라 안전 증명이 아니지만, 불일치는 주소 바꿔치기 신호로 승인 창·자율 승인 차단에 쓰인다.
    // 조회 실패는 결제를 막지 않는다.
    let mut agent_note = String::new();
    let agent = match agent_id {
        None => None,
        Some(_) if !erc8004::lookup_enabled() => {
            agent_note = ts!(
                "에이전트 신원 조회가 설정에서 꺼져 있습니다.",
                "Agent identity lookup is turned off in the wallet settings."
            )
            .to_string();
            None
        }
        Some(id) => match super::check_agent(id, to.trim(), None).await {
            Ok(trust) => Some(trust),
            Err(e) => {
                agent_note = e;
                None
            }
        },
    };

    // 조회에 최대 10초가 걸릴 수 있으므로 요청 작성 직전에 앱 생존을 다시 확인한다.
    if agent_id.is_some() && !payment::app_alive() {
        return Err(app_unavailable());
    }
    // 요청 작성 시점에 체인 필터를 통과한 대조 결과와 각인된 체인의 익스플로러 접두사를 그대로 사용해
    // 승인 창 표시·응답·탐색기 링크가 대기 중 네트워크 전환으로 어긋나지 않게 한다.
    let (id, agent, explorer_prefix) =
        payment::write_request_agent_with(
            &token,
            to.trim(),
            amount.trim(),
            memo.trim(),
            agent,
            project,
        )?;
    on_pending();

    match payment::await_result(&id, payment::APPROVAL_TIMEOUT).await {
        Some(r) => {
            let explorer = if r.tx_hash.is_empty() {
                String::new()
            } else {
                format!("{explorer_prefix}{}", r.tx_hash)
            };
            Ok(PayOutcome {
                status: r.status,
                tx_hash: r.tx_hash,
                detail: r.detail,
                explorer,
                agent,
                agent_note,
            })
        }
        // None은 미전송 확정 시에만 반환된다(전송 중 타임아웃이면 status "unknown").
        None => Err(ts!(
            "승인 시간(5분)이 지났습니다. 사용자가 응답하지 않았습니다.",
            "Approval timed out after 5 minutes — the user didn't respond."
        )
        .into()),
    }
}
