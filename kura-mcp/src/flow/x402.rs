// x402 유료 리소스 요청 오케스트레이션(probe → 402 파싱 → ERC-8004 대조 → GUI 승인 → 재요청).

use crate::chain::active_chain;
use crate::policy::worker::{HEADLESS_BLOCKED_PREFIX, HEADLESS_PAUSED_LOCKED_PREFIX};
use crate::erc8004;
use crate::fetch::{self, FetchRequest};
use crate::{cache, payment, tf, ts, x402};

use super::app_unavailable;
use super::deliver::{deliver_pinned, payment_url_ok, Delivery, MAX_BODY_BYTES};
use super::{X402Outcome, X402Result};

/// 무인 요청이 사람 승인 없이 끝나는 거절 결과(미결제 확정).
fn headless_declined(prefix: &str, reason: &str) -> X402Result {
    X402Result {
        outcome: X402Outcome::Declined {
            status: "failed".into(),
            detail: format!("{prefix}: {reason}"),
        },
        agent: None,
        agent_note: String::new(),
    }
}

/// 무인 요청은 앱을 깨우지 않는다. 꺼져 있거나 응답이 없으면 보류, 지원하지 않으면 차단이다.
fn headless_gate() -> Option<X402Result> {
    if !payment::app_alive() || payment::ui_stalled() {
        return Some(headless_declined(
            HEADLESS_PAUSED_LOCKED_PREFIX,
            &app_unavailable(),
        ));
    }
    if !payment::supports_headless_auto() {
        return Some(headless_declined(
            HEADLESS_BLOCKED_PREFIX,
            ts!(
                "지갑 앱이 무인 자동 결제를 지원하지 않습니다. 앱을 업데이트하십시오.",
                "The wallet app doesn't support unattended autopay. Update the app."
            ),
        ));
    }
    None
}

/// x402 유료 리소스를 요청한다(probe → 402 파싱 → GUI 서명 승인 → 결제 헤더 재요청).
/// `request`는 첫 요청과 결제 재요청에 동일하게 적용된다.
pub async fn run_x402(
    url: &str,
    request: &FetchRequest,
    memo: Option<&str>,
    agent_id: Option<u64>,
) -> Result<X402Result, String> {
    run_x402_with(url, request, memo, agent_id, &super::X402Options::default()).await
}

/// 프로젝트·캐시 우회 선택지를 받는 x402 요청.
pub async fn run_x402_with(
    url: &str,
    request: &FetchRequest,
    memo: Option<&str>,
    agent_id: Option<u64>,
    opts: &super::X402Options,
) -> Result<X402Result, String> {
    if !opts.project.is_empty() && !kura_shared::project_ok(&opts.project) {
        return Err(ts!(
            "프로젝트 이름은 앞뒤 공백·제어 문자 없이 64자 이내여야 합니다. 아무것도 결제하지 않았습니다.",
            "A project name must be 1–64 characters with no surrounding spaces or control characters. Nothing was paid."
        )
        .into());
    }
    let owner = crate::taint::current_owner();
    // 판매자가 허락한 기간 안의 같은 칸 응답은 판매자에게 묻지 않고 돌려준다.
    // KURA_AGENT 오타·손상 키는 캐시 조회로 우회하지 않고 여기서 즉시 차단한다.
    let scope = cache::Scope::current_for(url, request, opts.agent_id_override.as_deref())?;
    if let (Some(scope), false) = (&scope, opts.fresh) {
        if let Some(outcome) = cache::serve(scope, owner.as_deref(), &opts.project)? {
            return Ok(X402Result {
                outcome,
                agent: None,
                agent_note: String::new(),
            });
        }
    }
    let super::probe::ProbeResult {
        response: resp,
        hops,
        pin_peer,
    } = super::probe::probe_with(
        url.trim(),
        request,
        owner.as_deref(),
        opts.require_public_https,
    )
    .await?;
    let http_status = resp.status().as_u16();
    if http_status != 402 {
        let body = fetch::read_response_for(resp, owner.as_deref()).await?;
        // 결제 없는 응답에서는 불필요한 에이전트 RPC 조회를 수행하지 않는다.
        return Ok(X402Result {
            outcome: X402Outcome::NotPaid { http_status, body },
            agent: None,
            agent_note: String::new(),
        });
    }

    // 리다이렉트를 거쳤을 수 있으므로 402를 반환한 최종 URL을 결제 대상으로 고정한다.
    let final_url = resp.url().clone();
    let peer = resp.remote_addr();
    // 2) 결제 요구 파싱(V2는 `payment-required` 헤더, V1은 본문).
    let pr_header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    // 402 본문도 스트리밍 상한으로 읽어 거대 응답을 차단한다.
    let (body402_bytes, truncated) =
        fetch::read_limited_for(resp, MAX_BODY_BYTES as usize, owner.as_deref()).await?;
    // 평문 HTTP(로컬 루프백 제외)에서는 결제하지 않는다(HTTPS→HTTP 다운그레이드 포함).
    // EIP-3009 인가는 수취인·금액만 묶고 HTTP 메서드·본문은 묶지 않으므로 중간자 탈취 위험이 있다.
    let destination_ok = if opts.require_public_https {
        final_url.scheme() == "https"
            && kura_shared::validate_public_https_url(final_url.as_str()).is_ok()
    } else {
        payment_url_ok(&final_url)
    };
    if !destination_ok {
        return Err(if opts.require_public_https {
            tf!(
                "공개 https 주소가 아니어서 결제하지 않았습니다: {}",
                "Not paying because this isn't a public https address: {}",
                final_url
            )
        } else {
            tf!(
                "이 주소는 암호화되지 않은 http 라 결제하지 않았습니다: {}",
                "Not paying over unencrypted http: {}",
                final_url
            )
        });
    }

    if truncated {
        return Err(ts!(
            "402 응답 본문이 너무 큽니다.",
            "The 402 response body is too large"
        )
        .into());
    }
    let body402 = String::from_utf8_lossy(&body402_bytes).into_owned();
    let required = x402::parse_required(pr_header.as_deref(), &body402).map_err(|e| {
        tf!(
            "402 응답 형식을 해석하지 못했습니다: {e}",
            "Couldn't parse the 402 response: {e}"
        )
    })?;
    // 요구 선택·대조·요청 각인에 같은 체인 스냅샷을 사용한다.
    let picked = active_chain();
    let req = x402::pick_requirement_for(&required, &picked)?;
    let amount_usdc = x402::base_units_to_usdc(&req.amount)?;
    // 가격 상한은 앱 확인·조회·요청 작성보다 먼저 본다. 넘으면 어떤 서명도 요청하지 않는다.
    if let Some(max_micro) = opts.max_price_micro_usdc {
        let required_units = req.amount.trim().parse::<u128>().map_err(|_| {
            ts!(
                "402 응답의 결제 금액을 해석하지 못했습니다.",
                "Couldn't parse the amount in the 402 response."
            )
            .to_string()
        })?;
        if required_units > u128::from(max_micro) {
            return Ok(X402Result {
                outcome: X402Outcome::SkippedPrice {
                    required_usdc: amount_usdc,
                    max_usdc: x402::base_units_to_usdc(&max_micro.to_string())?,
                    pay_to: req.pay_to,
                    resource: final_url.to_string(),
                },
                agent: None,
                agent_note: String::new(),
            });
        }
    }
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

    // 같은 판매자에게 짧은 시간에 되풀이 결제하는 고리는 승인 창 전에 끊는다.
    cache::seller_check(picked.chain_id, &final_url)?;

    // 3) 에이전트 RPC 조회 전에 앱 생존·single-flight를 먼저 확인한다.
    if opts.headless_auto_only {
        if let Some(stop) = headless_gate() {
            return Ok(stop);
        }
    } else if !payment::ensure_app_alive().await {
        return Err(app_unavailable());
    }
    if payment::has_pending() {
        return Err(ts!(
            "승인 대기 중인 결제가 있습니다. 먼저 처리한 뒤 다시 요청하십시오.",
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
                "에이전트 신원 조회가 설정에서 꺼져 있습니다.",
                "Agent identity lookup is turned off in the wallet settings."
            )
            .to_string();
            None
        }
        // 서버 주장 `resource`가 아닌 실제 결제 대상 `final_url`과 대조한다.
        Some(id) => match super::check_agent(id, req.pay_to.trim(), Some(&final_url)).await {
            Ok(trust) => Some(trust),
            Err(e) => {
                agent_note = e;
                None
            }
        },
    };

    // 5) GUI 서명 요청. 조회 후 앱 생존과 체인 일치 여부를 다시 확인한다.
    if opts.headless_auto_only {
        if let Some(stop) = headless_gate() {
            return Ok(stop);
        }
    } else if !payment::app_alive() {
        return Err(app_unavailable());
    }
    // 준비 도중 네트워크가 바뀌었으면 요청을 쓰지 않고 중단한다.
    if active_chain().chain_id != picked.chain_id {
        return Err(ts!(
            "결제를 준비하는 사이 네트워크가 바뀌었습니다. 아무것도 결제하지 않았습니다 — 다시 시도하십시오.",
            "The network changed while this payment was being prepared. Nothing was paid — try again."
        )
        .into());
    }
    // 요청에 실제 반영된 대조 결과만 응답에 포함한다.
    let claimed = payment::write_x402_request_with_options(
        req.pay_to.trim(),
        &amount_usdc,
        &memo,
        &resource,
        agent,
        picked.chain_id,
        &hops,
        payment::X402RequestMeta {
            project: &opts.project,
            headless_auto_only: opts.headless_auto_only,
            agent_override: opts.agent_id_override.as_deref(),
        },
    )?;
    let agent = claimed.agent;
    let wait = if opts.headless_auto_only {
        payment::HEADLESS_APPROVAL_TIMEOUT
    } else {
        payment::APPROVAL_TIMEOUT
    };
    let result = match payment::await_result_at(&claimed.dir, &claimed.id, wait).await {
        Some(r) => r,
        // None은 미전송 확정 시에만 반환된다(서명 진행 중 타임아웃이면 status "unknown").
        None if opts.headless_auto_only => {
            return Err(ts!(
                "지갑 앱이 30초 안에 무인 결제를 처리하지 못했습니다. 아무것도 결제하지 않았습니다.",
                "The wallet app didn't handle the unattended payment within 30 seconds. Nothing was paid."
            )
            .into());
        }
        None => {
            return Err(ts!(
                "승인 시간(5분)이 지났습니다. 사용자가 응답하지 않았습니다.",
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
                    "지갑이 서명을 끝내기 전에 기다림이 끝났습니다. 서명은 서버로 보내지 않았으니 아무것도 결제되지 않았습니다 — 다시 시도해도 됩니다.",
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
        "승인됐지만 서명 페이로드가 비어 있습니다.",
        "Approved, but the signature payload is empty"
    ))?;
    // 프로토콜 버전에 맞는 제출 헤더(V2: PAYMENT-SIGNATURE, V1: X-PAYMENT)를 조립한다.
    x402::verify_authorization(&req, &payment, &claimed.from, &picked)?;
    let sub = required.build_submission(&req, &payment)?;
    let pin = if pin_peer {
        Some(final_url.host_str().zip(peer).ok_or(ts!(
            "결제 서버 주소를 확인하지 못했습니다.",
            "Could not verify the payment server address."
        ))?)
    } else {
        None
    };
    if let Some(mark) = &opts.submit_mark {
        let start = crate::policy::worker::WorkerRunStart {
            amount_usdc: amount_usdc.clone(),
            ..mark.start.clone()
        };
        crate::policy::worker::mark_worker_run_sent_in(&mark.dir, start).map_err(|e| {
            tf!(
                "실행 기록을 남기지 못해 서명을 보내지 않았습니다. 아무것도 결제하지 않았습니다: {e}",
                "Couldn't write the run record, so the signature wasn't sent and nothing was paid: {e}"
            )
        })?;
    }
    let root_owner = claimed.root_owner.clone();
    let nonce = payment.authorization.nonce.clone();
    let outcome = deliver_pinned(
        Delivery {
            dir: Some(&claimed.dir),
            sub,
            url: final_url.as_str(),
            request,
            payment_nonce: Some(&payment.authorization.nonce),
            expect: x402::SettlementExpect::new(
                required.version,
                picked.chain_id,
                &payment.authorization,
            ),
            root_owner: claimed.root_owner,
            explorer_prefix: picked.explorer_tx_prefix,
            amount: amount_usdc,
            pay_to: req.pay_to,
            resource,
            opts,
        },
        pin,
    )
    .await?;
    let response = cache::take_paid_response(&nonce);
    if let Some(scope) = &scope {
        cache::keep_paid_in(
            &claimed.dir,
            &cache::PaidFacts {
                scope,
                final_url: &final_url,
                redirected: hops.len() != 1,
                chain_id: picked.chain_id,
                from: &claimed.from,
                root_owner: root_owner.as_deref(),
                response,
            },
            &outcome,
            payment::now_secs(),
        );
    }
    Ok(X402Result {
        outcome,
        agent,
        agent_note,
    })
}
