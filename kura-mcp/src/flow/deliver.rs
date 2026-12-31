// x402 HTTP 클라이언트 보안 정책(리다이렉트 차단·HTTPS 검증)과 결제 재요청 제출.
// 서명 전송 이후의 연결 오류·정산 증빙 기록·불완전 응답 경고를 처리한다.

use crate::fetch::{self, FetchRequest};
use crate::x402::SettlementEvidence;
use crate::{payment, tf, ts, x402};
use std::path::Path;

use super::X402Outcome;

mod receipt;
#[cfg(test)]
mod tests;

/// 402 응답 본문 크기 상한(바이트). 콘텐츠 응답 상한은 `fetch::MAX_RESPONSE_BYTES`.
pub(super) const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// 결제 재요청 타임아웃(이미지 생성 등 장시간 유료 API의 정산 후 응답 유실 방지).
const PAID_SIGNED_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

fn payment_client(pin: Option<(&str, std::net::SocketAddr)>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(PAID_SIGNED_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never());
    if let Some((host, addr)) = pin {
        builder = builder.no_proxy().resolve(host, addr);
    }
    build_client(builder)
}

pub(super) fn build_client(builder: reqwest::ClientBuilder) -> Result<reqwest::Client, String> {
    builder.build().map_err(|e| {
        tf!(
            "HTTP 클라이언트를 만들지 못했습니다: {e}",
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

pub(super) fn seller_settlement_link(
    evidence: &SettlementEvidence,
    explorer_prefix: &str,
) -> (String, String) {
    match evidence {
        SettlementEvidence::Verified { tx } | SettlementEvidence::Pending { tx }
            if !tx.is_empty() =>
        {
            (tx.clone(), format!("{explorer_prefix}{tx}"))
        }
        _ => (String::new(), String::new()),
    }
}

/// 결제 재요청 제출 파라미터.
pub(super) struct Delivery<'a> {
    /// 요청 작성 시점에 고정한 데이터 폴더(`None`이면 현재 `data_dir()` 사용).
    pub(super) dir: Option<&'a Path>,
    pub(super) sub: x402::Submission,
    /// 402를 반환한 최종 URL(리다이렉트 없이 이 URL에만 결제 헤더 전송).
    pub(super) url: &'a str,
    /// 첫 요청과 동일한 요청 정의.
    pub(super) request: &'a FetchRequest,
    /// 서명 인가 nonce(GUI 내역의 "signed" 항목과 정산 기록 매칭용).
    pub(super) payment_nonce: Option<&'a str>,
    pub(super) expect: x402::SettlementExpect<'a>,
    pub(super) root_owner: Option<String>,
    /// 결제 체인의 익스플로러 tx URL 접두사.
    pub(super) explorer_prefix: &'static str,
    pub(super) amount: String,
    pub(super) pay_to: String,
    pub(super) resource: String,
    /// 영수증에 넣을 프로젝트 등 부가 선택지.
    pub(super) opts: &'a super::X402Options,
}

/// 결제 헤더를 붙여 재요청하고 응답을 `X402Outcome`으로 변환한다.
#[cfg(test)]
pub(super) async fn deliver(d: Delivery<'_>) -> Result<X402Outcome, String> {
    deliver_pinned(d, None).await
}

pub(super) async fn deliver_pinned(
    d: Delivery<'_>,
    pin: Option<(&str, std::net::SocketAddr)>,
) -> Result<X402Outcome, String> {
    let Delivery {
        dir,
        sub,
        url,
        request,
        payment_nonce,
        expect,
        root_owner,
        explorer_prefix,
        amount,
        pay_to,
        resource,
        opts,
    } = d;
    let pay_client = payment_client(pin)?;
    let paid_resp = match request
        .apply(&pay_client, url)
        .header(sub.header_name, &sub.value)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            if let Ok(source) = reqwest::Url::parse(url) {
                let _ = crate::taint::record_partial(root_owner.as_deref(), &source);
            }
            let e = e.without_url();
            let msg = tf!("결제 재요청을 보내지 못했습니다: {e}", "The paid re-request failed: {e}");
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
    // 캐시 기간과 출처 재검사용 헤더는 결제 재요청 응답에만 있다.
    crate::cache::note_paid_response(payment_nonce, paid_resp.headers());
    let mut settlement_raw = paid_resp
        .headers()
        .get(sub.response_header)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_default();
    let http_ok = paid_resp.status().is_success();
    let evidence = x402::classify_settlement(http_ok, &settlement_raw, &expect);
    let record = payment_nonce
        .zip(evidence.record())
        .map(|(nonce, (tx, success))| payment::SettlementRecord {
            chain_id: expect.chain_id,
            nonce: nonce.into(),
            tx: tx.into(),
            success,
            authorizer: Some(expect.payer.into()),
            root_owner: root_owner.clone(),
        });
    let signer = payment_nonce.and_then(payment::take_request_signer);
    // 영수증을 붙일 수 있는 성공 정산만 본문을 받을 때까지 기록을 미루고, 나머지는 지금 남긴다.
    let deferred = match record {
        Some(r) if r.success && http_ok && signer.is_some() => {
            Some(receipt::Deferred::new(dir.map(Path::to_path_buf), r))
        }
        Some(r) => {
            receipt::write_in(dir, &r, None);
            None
        }
        None => None,
    };
    let (settlement_tx, settlement_explorer) = seller_settlement_link(&evidence, explorer_prefix);
    let received = fetch::read_response_for(paid_resp, root_owner.as_deref()).await;
    // 출처 추적에 실패해 본문을 넘기지 못한 응답은 받은 것으로 보지 않는다.
    let digest = received.as_ref().ok().and_then(receipt::content_digest);
    let (body, notice) = paid_content(received, &mut settlement_raw);
    if let (Some(deferred), Some(signer)) = (deferred, signer) {
        let signed = deferred.record().and_then(|record| {
            let input = receipt::ReceiptInput {
                record,
                pay_to: &pay_to,
                amount: &amount,
                method: request.method.as_str(),
                resource: &resource,
                project: &opts.project,
                content_type: &body.content_type,
                digest,
            };
            receipt::sign_in(dir, &input, &signer, opts.agent_id_override.as_deref())
        });
        deferred.finish(signed);
    }

    Ok(X402Outcome::Paid {
        notice,
        http_status: paid_status,
        evidence,
        amount,
        pay_to,
        resource,
        settlement: settlement_raw,
        settlement_tx,
        settlement_explorer,
        body,
    })
}

pub(super) fn response_notice(body: &fetch::FetchedBody) -> String {
    let mut notices = Vec::new();
    if body.save_failed {
        notices.push(ts!(
            "응답을 파일로 저장하지 못했습니다(저장 폴더 권한이나 디스크 공간). 다시 요청하면 또 결제될 수 있습니다. 사용자에게 알리십시오.",
            "The response couldn't be saved to a file (folder permission or disk space). Asking again may pay twice. Tell the user."
        ));
    }
    if body.incomplete {
        notices.push(ts!(
            "응답을 끝까지 받지 못했습니다(연결이 끊겼거나 크기 상한을 넘음). 다시 요청하면 또 결제될 수 있습니다. body나 saved_file에 남은 내용을 확인하고 사용자에게 알리십시오.",
            "The response didn't arrive in full (cut off, or over the size limit). Asking again may pay twice. Check body or saved_file for partial content and tell the user."
        ));
    }
    notices.join("\n")
}

/// 서명을 전송한 뒤에는 추적 실패를 미결제 오류로 바꾸지 않는다.
pub(super) fn paid_content(
    received: Result<fetch::FetchedBody, String>,
    settlement: &mut String,
) -> (fetch::FetchedBody, String) {
    match received {
        Ok(body) => {
            let notice = response_notice(&body);
            (body, notice)
        }
        Err(_) => {
            settlement.clear();
            (
                fetch::FetchedBody::default(),
                super::outcome::withheld_notice(),
            )
        }
    }
}
