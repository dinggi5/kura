// x402 유료 리소스 요청 오케스트레이션(probe → 402 파싱 → ERC-8004 대조 → GUI 승인 → 재요청).

use crate::chain::active_chain;
use crate::erc8004;
use crate::fetch::{self, FetchRequest};
use crate::{payment, tf, ts, x402};

use super::app_unavailable;
use super::deliver::{
    deliver, http_client, http_client_no_redirect, payment_url_ok, Delivery, MAX_BODY_BYTES,
};
use super::{X402Outcome, X402Result};

/// x402 유료 리소스를 요청한다(probe → 402 파싱 → GUI 서명 승인 → 결제 헤더 재요청).
/// `request`는 첫 요청과 결제 재요청에 동일하게 적용된다.
pub async fn run_x402(
    url: &str,
    request: &FetchRequest,
    memo: Option<&str>,
    agent_id: Option<u64>,
) -> Result<X402Result, String> {
    let url = url.trim().to_string();
    // 인자 없는 기본 GET만 첫 요청에서 리다이렉트를 따른다.
    let follow = request.is_plain_get();
    let client = if follow {
        http_client()?
    } else {
        http_client_no_redirect()?
    };

    // 1) 첫 요청 전송. 402가 아니면 결제 없이 본문을 반환한다.
    let resp = request
        .apply(&client, &url)
        .send()
        .await
        .map_err(|e| tf!("요청 실패: {e}", "The request failed: {e}"))?;
    let http_status = resp.status().as_u16();
    if !follow && matches!(http_status, 301 | 302 | 303 | 307 | 308) {
        // 상대 경로 Location은 요청 URL 기준으로 절대화해 안내한다.
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|l| {
                resp.url()
                    .join(l)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| l.to_string())
            })
            .unwrap_or_else(|| "?".to_string());
        return Err(tf!(
            "서버가 다른 주소로 가라고 했어요(HTTP {http_status} → {location}). 그 주소로 다시 요청하세요. 아무것도 결제하지 않았어요.",
            "The server redirected this request (HTTP {http_status} → {location}). Send it to that address instead. Nothing was paid.",
        ));
    }
    if http_status != 402 {
        let body = fetch::read_response(resp).await;
        // 결제 없는 응답에서는 불필요한 에이전트 RPC 조회를 수행하지 않는다.
        return Ok(X402Result {
            outcome: X402Outcome::NotPaid { http_status, body },
            agent: None,
            agent_note: String::new(),
        });
    }

    // 리다이렉트를 거쳤을 수 있으므로 402를 반환한 최종 URL을 결제 대상으로 고정한다.
    let final_url = resp.url().clone();
    // 평문 HTTP(로컬 루프백 제외)에서는 결제하지 않는다(HTTPS→HTTP 다운그레이드 포함).
    // EIP-3009 인가는 수취인·금액만 묶고 HTTP 메서드·본문은 묶지 않으므로 중간자 탈취 위험이 있다.
    if !payment_url_ok(&final_url) {
        return Err(tf!(
            "이 주소는 암호화되지 않은 http 라 결제하지 않았어요: {}",
            "Not paying over unencrypted http: {}",
            final_url
        ));
    }

    // 2) 결제 요구 파싱(V2는 `payment-required` 헤더, V1은 본문).
    let pr_header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    // 402 본문도 스트리밍 상한으로 읽어 거대 응답을 차단한다.
    let (body402_bytes, truncated) = fetch::read_limited(resp, MAX_BODY_BYTES as usize).await?;
    if truncated {
        return Err(ts!(
            "402 응답 본문이 너무 큽니다",
            "The 402 response body is too large"
        )
        .into());
    }
    let body402 = String::from_utf8_lossy(&body402_bytes).into_owned();
    let required = x402::parse_required(pr_header.as_deref(), &body402).map_err(|e| {
        tf!(
            "402 형식 파싱 실패: {e}",
            "Couldn't parse the 402 response: {e}"
        )
    })?;
    // 요구 선택·대조·요청 각인에 같은 체인 스냅샷을 사용한다.
    let picked = active_chain();
    let req = x402::pick_requirement_for(&required, &picked)?;
    // 이후 에이전트 조회 중 네트워크가 바뀌는지 검증하기 위해 선택 시점 체인을 고정한다.
    let picked_chain = picked.chain_id;
    let picked_explorer = picked.explorer_tx_prefix;
    let amount_usdc = x402::base_units_to_usdc(&req.amount)?;
    // 승인 창·내역·응답에 표시하는 리소스 URL은 서버가 402에 적은 주장값이 아니라
    // 실제 결제 대상인 `final_url`을 사용한다(신뢰 도메인 사칭 방지).
    let resource = final_url.to_string();
    // 승인 사유 우선순위: 호출자 memo > 서버 description > 빈 문자열.
    let memo = memo
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            let d = required.description(&req);
            (!d.is_empty()).then_some(d)
        })
        .unwrap_or_default();

    // 3) 에이전트 RPC 조회 전에 앱 생존·single-flight를 먼저 확인한다.
    if !payment::ensure_app_alive().await {
        return Err(app_unavailable());
    }
    if payment::has_pending() {
        return Err(ts!(
            "이미 승인 대기 중인 결제가 있어요. 먼저 처리한 뒤 다시 요청하세요.",
            "A payment is already waiting for approval. Let the user handle it, then ask again."
        )
        .into());
    }

    // 4) ERC-8004 대조(`agent_id` 지정 시). 조회 실패는 결제를 막지 않는다.
    let mut agent_note = String::new();
    let agent = match agent_id {
        None => None,
        Some(_) if !erc8004::lookup_enabled() => {
            agent_note = ts!(
                "에이전트 신원 조회가 설정에서 꺼져 있어요.",
                "Agent identity lookup is turned off in the wallet settings."
            )
            .to_string();
            None
        }
        // 서버 주장 `resource`가 아닌 실제 결제 대상 `final_url`과 대조한다.
        Some(id) => match erc8004::lookup(id).await {
            Ok(rec) => Some(erc8004::trust_from(
                &rec,
                req.pay_to.trim(),
                final_url.as_str(),
            )),
            Err(e) => {
                agent_note = e;
                None
            }
        },
    };

    // 5) GUI 서명 요청. 조회 후 앱 생존과 체인 일치 여부를 다시 확인한다.
    if !payment::app_alive() {
        return Err(app_unavailable());
    }
    // 준비 도중 네트워크가 바뀌었으면 요청을 쓰지 않고 중단한다.
    if active_chain().chain_id != picked_chain {
        return Err(ts!(
            "결제를 준비하는 사이 네트워크가 바뀌었어요. 아무것도 결제하지 않았습니다 — 다시 시도하세요.",
            "The network changed while this payment was being prepared. Nothing was paid — try again."
        )
        .into());
    }
    // 요청에 실제 반영된 대조 결과만 응답에 포함한다.
    let (id, agent) = payment::write_x402_request(
        req.pay_to.trim(),
        &amount_usdc,
        &memo,
        &resource,
        agent,
        picked_chain,
    )?;
    let result = match payment::await_result(&id, payment::APPROVAL_TIMEOUT).await {
        Some(r) => r,
        // None은 미전송 확정 시에만 반환된다(서명 진행 중 타임아웃이면 status "unknown").
        None => {
            return Err(ts!(
                "승인 시간 초과(5분). 사용자가 응답하지 않았어요.",
                "Approval timed out after 5 minutes — the user didn't respond."
            )
            .into());
        }
    };
    // x402는 이 프로세스만 서명을 서버로 전송하므로 서명 완료 전 대기 종료는 미전송 확정이다.
    if result.status == "unknown" {
        return Ok(X402Result {
            outcome: X402Outcome::Declined {
                status: "failed".into(),
                detail: ts!(
                    "지갑이 서명을 끝내기 전에 기다림이 끝났어요. 서명은 서버로 보내지 않았으니 아무것도 결제되지 않았습니다 — 다시 시도해도 됩니다.",
                    "This call stopped waiting before the wallet finished signing. The signature was never sent to the server, so nothing was paid — it is safe to try again."
                )
                .into(),
            },
            agent,
            agent_note,
        });
    }
    if result.status != "approved" {
        return Ok(X402Result {
            outcome: X402Outcome::Declined {
                status: result.status, // rejected | failed
                detail: result.detail,
            },
            agent,
            agent_note,
        });
    }
    // 6) 서명된 결제 인가를 헤더로 조립해 재요청한다.
    let payment = result.x402.ok_or(ts!(
        "승인됐지만 서명 페이로드가 비어 있어요",
        "Approved, but the signature payload is empty"
    ))?;
    // 프로토콜 버전에 맞는 제출 헤더(V2: PAYMENT-SIGNATURE, V1: X-PAYMENT)를 조립한다.
    let sub = required.build_submission(&req, &payment)?;
    let outcome = deliver(Delivery {
        sub,
        url: final_url.as_str(),
        request,
        payment_nonce: Some(payment.authorization.nonce),
        explorer_prefix: picked_explorer,
        chain_id: picked_chain,
        amount: amount_usdc,
        pay_to: req.pay_to,
        resource,
    })
    .await?;
    Ok(X402Result {
        outcome,
        agent,
        agent_note,
    })
}
