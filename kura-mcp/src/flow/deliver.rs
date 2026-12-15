// x402 HTTP 클라이언트 보안 정책(리다이렉트 차단·HTTPS 검증)과 결제 재요청 제출.
// 서명 전송 이후의 연결 오류·정산 증빙 기록·불완전 응답 경고를 처리한다.

use crate::fetch::{self, FetchRequest};
use crate::{payment, tf, ts, x402};

use super::X402Outcome;

/// 402 응답 본문 크기 상한(바이트). 콘텐츠 응답 상한은 `fetch::MAX_RESPONSE_BYTES`.
pub(super) const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// 첫 요청 타임아웃.
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 결제 재요청 타임아웃(이미지 생성 등 장시간 유료 API의 정산 후 응답 유실 방지).
const PAID_SIGNED_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// 옵션 없는 기본 GET의 첫 probe 전용 클라이언트(결제 헤더가 없어 리다이렉트 추적 허용).
/// method·headers·body가 있으면 301/302의 메서드 변환과 타 호스트 헤더 전달을 막기 위해 사용하지 않는다.
pub(super) fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| {
            tf!(
                "HTTP 클라이언트 생성 실패: {e}",
                "Couldn't create the HTTP client: {e}"
            )
        })
}

/// 리다이렉트를 따라가지 않는 HTTP 클라이언트(`Policy::none`).
/// PAYMENT-SIGNATURE/X-PAYMENT 헤더가 리다이렉트를 통해 다른 origin으로 유출되는 것을 방지한다.
pub(super) fn http_client_no_redirect() -> Result<reqwest::Client, String> {
    http_client_no_redirect_for(HTTP_TIMEOUT)
}

fn http_client_no_redirect_for(timeout: std::time::Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| {
            tf!(
                "HTTP 클라이언트 생성 실패: {e}",
                "Couldn't create the HTTP client: {e}"
            )
        })
}

/// 결제 헤더 전송이 허용된 URL인지 판별한다(HTTPS 또는 로컬 루프백 HTTP만 허용).
pub(super) fn payment_url_ok(u: &reqwest::Url) -> bool {
    if u.scheme() == "https" {
        return true;
    }
    if u.scheme() != "http" {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    let d = host.trim_end_matches('.').to_ascii_lowercase();
    d == "localhost" || d.ends_with(".localhost")
}

/// 판매자 정산 증빙에서 tx 해시와 익스플로러 링크를 생성한다(온체인 미검증).
/// 2xx·성공·유효한 tx 해시 형식일 때만 링크를 만들어 임의 URL 주입을 방지한다.
pub(super) fn seller_settlement_link(
    http_ok: bool,
    settlement: &str,
    explorer_prefix: &str,
) -> (String, String) {
    match x402::parse_settlement(settlement) {
        Some((tx, true)) if http_ok && x402::is_tx_hash(&tx) => {
            let link = format!("{explorer_prefix}{tx}");
            (tx, link)
        }
        _ => (String::new(), String::new()),
    }
}

/// 결제 재요청 제출 파라미터.
pub(super) struct Delivery<'a> {
    pub(super) sub: x402::Submission,
    /// 402를 반환한 최종 URL(리다이렉트 없이 이 URL에만 결제 헤더 전송).
    pub(super) url: &'a str,
    /// 첫 요청과 동일한 요청 정의.
    pub(super) request: &'a FetchRequest,
    /// 서명 인가 nonce(GUI 내역의 "signed" 항목과 정산 기록 매칭용).
    pub(super) payment_nonce: Option<String>,
    /// 결제 체인의 익스플로러 tx URL 접두사.
    pub(super) explorer_prefix: &'static str,
    /// 결제 시점 체인 ID(대기 중 체인 전환과 무관하게 해당 체인 정산 파일에 기록).
    pub(super) chain_id: u64,
    pub(super) amount: String,
    pub(super) pay_to: String,
    pub(super) resource: String,
}

/// 결제 헤더를 붙여 재요청하고 응답을 `X402Outcome`으로 변환한다.
pub(super) async fn deliver(d: Delivery<'_>) -> Result<X402Outcome, String> {
    let Delivery {
        sub,
        url,
        request,
        payment_nonce,
        explorer_prefix,
        chain_id,
        amount,
        pay_to,
        resource,
    } = d;
    // 리다이렉트를 차단한 클라이언트로 최종 URL에만 결제 헤더를 전송한다.
    let pay_client = http_client_no_redirect_for(PAID_SIGNED_TIMEOUT)?;
    let paid_resp = match request
        .apply(&pay_client, url)
        .header(sub.header_name, &sub.value)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = tf!("결제 재요청 실패: {e}", "The paid re-request failed: {e}");
            // TCP 연결 수립 이후의 오류는 서명이 이미 서버에 도달해 정산됐을 수 있으므로
            // `Err` 대신 `PaidNoContent`(unknown)로 반환해 이중 결제를 방지한다.
            // `is_connect()`일 때만 미전송 확정 에러로 처리한다.
            if !e.is_connect() {
                return Ok(X402Outcome::PaidNoContent {
                    notice: x402::signed_unknown_notice(&msg),
                    reason: "unknown".into(),
                });
            }
            return Err(msg);
        }
    };
    let paid_status = paid_resp.status().as_u16();
    let settlement = paid_resp
        .headers()
        .get(sub.response_header)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_default();
    let body = fetch::read_response(paid_resp).await;

    // 2xx 응답일 때만 정산 증빙을 기록해 비-2xx 위조 헤더로 GUI 내역이 오염되는 것을 막는다.
    let http_ok = (200..300).contains(&paid_status);
    if http_ok && !settlement.is_empty() {
        if let (Some(nonce), Some((tx, success))) =
            (&payment_nonce, x402::parse_settlement(&settlement))
        {
            let _ = payment::record_settlement(chain_id, nonce, &tx, success);
        }
    }
    let (settlement_tx, settlement_explorer) =
        seller_settlement_link(http_ok, &settlement, explorer_prefix);

    // 2xx여도 정산 증빙이 `success: false`이면 정산 완료로 보지 않고 unknown으로 처리한다.
    let ok = http_ok && !x402::settlement_says_failed(&settlement);

    let notice = if body.save_failed {
        // 결제 후 응답 저장 실패(재요청 시 이중 결제 경고).
        ts!(
            "결제한 응답을 파일로 저장하지 못했어요(저장 폴더 권한이나 디스크 공간). 다시 요청하면 또 결제돼요 — 사용자에게 알리고, 저장 문제를 고친 뒤에 다시 할지 물어보세요.",
            "The paid response couldn't be saved to a file (folder permission or disk space). Asking again pays again — tell the user and ask before retrying once saving is fixed."
        )
        .to_string()
    } else if body.incomplete {
        // 결제 후 응답 불완전(재요청 시 이중 결제 경고).
        ts!(
            "결제 뒤 응답을 끝까지 받지 못했어요(끊겼거나 크기 상한을 넘음). 다시 요청하면 또 결제될 수 있어요 — 남긴 부분이 있으면 body·saved_file 에 있어요. 사용자에게 알리세요.",
            "The response after payment didn't arrive in full (cut off, or over the size limit). Asking again may pay again — whatever was kept is in body / saved_file. Tell the user."
        )
        .to_string()
    } else {
        String::new()
    };

    Ok(X402Outcome::Paid {
        notice,
        http_status: paid_status,
        ok,
        amount,
        pay_to,
        resource,
        settlement,
        settlement_tx,
        settlement_explorer,
        body,
    })
}
