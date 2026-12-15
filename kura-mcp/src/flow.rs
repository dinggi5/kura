// MCP(main.rs)와 CLI(bin/kura.rs)가 공유하는 결제·x402 실행 흐름.
// 리다이렉트 차단·single-flight·정산 게이팅·승인 대기 등 보안 경로를 한 곳에 유지한다.
// 비밀번호는 다루지 않으며, 서명·전송·한도·긴급잠금은 GUI 앱이 파일 IPC로 수행한다.

use crate::chain::active_chain;
use crate::erc8004::{self, AgentTrust};
use crate::fetch::{self, FetchRequest, FetchedBody};
use crate::{payment, x402};
use crate::{tf, ts};

/// 402 응답 본문 크기 상한(바이트). 콘텐츠 응답 상한은 `fetch::MAX_RESPONSE_BYTES`.
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// 옵션 없는 기본 GET의 첫 probe 전용 클라이언트(결제 헤더가 없어 리다이렉트 추적 허용).
/// method·headers·body가 있으면 301/302의 메서드 변환과 타 호스트 헤더 전달을 막기 위해 사용하지 않는다.
fn http_client() -> Result<reqwest::Client, String> {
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
fn http_client_no_redirect() -> Result<reqwest::Client, String> {
    http_client_no_redirect_for(HTTP_TIMEOUT)
}

/// 첫 요청 타임아웃.
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 결제 재요청 타임아웃(이미지 생성 등 장시간 유료 API의 정산 후 응답 유실 방지).
const PAID_SIGNED_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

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
fn payment_url_ok(u: &reqwest::Url) -> bool {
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

/// 승인 불가 사유 안내 메시지를 반환한다.
/// GUI는 지갑 미생성·평문 상태에서는 하트비트를 기록하지 않으므로,
/// WebView 무응답(`ui_stalled`), 지갑 상태(`none`/`legacy`), 앱 미실행을 구분해 안내한다.
fn app_unavailable() -> String {
    // 프로세스는 살아 있으나 WebView가 무응답인 경우.
    if payment::ui_stalled() {
        return ts!(
            "지갑 앱 화면이 응답하지 않아요. 앱을 완전히 종료했다 다시 켠 뒤 시도하세요.",
            "The wallet app's window isn't responding. Quit the app completely, open it again, then try."
        )
        .to_string();
    }
    match crate::wallet::wallet_status().map(|s| s.state) {
        Ok(s) if s == "none" => ts!(
            "지갑을 아직 만들지 않았어요. 지갑 앱에서 지갑을 만든 뒤 다시 시도하세요.",
            "The wallet hasn't been created yet. Create one in the wallet app, then try again."
        )
        .to_string(),
        Ok(s) if s == "legacy" => ts!(
            "지갑에 비밀번호가 아직 없어요. 지갑 앱에서 비밀번호 설정을 끝낸 뒤 다시 시도하세요.",
            "The wallet isn't password-protected yet. Finish setting a password in the wallet app, then try again."
        )
        .to_string(),
        // 지갑 파일이 있거나 상태를 읽지 못한 경우 앱 실행을 안내한다.
        _ => ts!(
            "지갑 앱이 실행 중이 아니에요. 앱을 켠 뒤 다시 시도하세요.",
            "The wallet app isn't running. Open it and try again."
        )
        .to_string(),
    }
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
    let token = token.trim().to_uppercase();
    if token != "USDC" && token != "ETH" {
        return Err(ts!(
            "token은 USDC 또는 ETH 여야 합니다",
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
            "이미 승인 대기 중인 결제가 있어요. 먼저 처리한 뒤 다시 요청하세요.",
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
                "에이전트 신원 조회가 설정에서 꺼져 있어요.",
                "Agent identity lookup is turned off in the wallet settings."
            )
            .to_string();
            None
        }
        Some(id) => match erc8004::lookup(id).await {
            Ok(rec) => Some(erc8004::trust_from(&rec, to.trim(), "")),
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
        payment::write_request_agent(&token, to.trim(), amount.trim(), memo.trim(), agent)?;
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
            "승인 시간 초과(5분). 사용자가 응답하지 않았어요.",
            "Approval timed out after 5 minutes — the user didn't respond."
        )
        .into()),
    }
}

/// x402 리소스 요청 결과.
// 호출당 1회 생성되어 즉시 직렬화되므로 배리언트 크기 차이를 허용한다.
#[allow(clippy::large_enum_variant)]
pub enum X402Outcome {
    /// 402 응답이 아니어 결제 없이 본문을 수신함.
    NotPaid { http_status: u16, body: FetchedBody },
    /// 결제가 필요했으나 승인되지 않음(`rejected` | `failed`).
    Declined { status: String, detail: String },
    /// 서명된 인가를 전송했으나 응답을 받지 못함(정산 여부 불명, 자동 재결제 방지용).
    PaidNoContent {
        /// 상태 사유(`"unknown"`).
        reason: String,
        notice: String,
    },
    /// 결제 헤더를 전송하고 서버 응답을 수신함.
    Paid {
        /// 재결제 주의 안내(저장 실패·응답 불완전 시에만 비어 있지 않음).
        notice: String,
        http_status: u16,
        /// 2xx이면서 정산 실패 표시가 없는지 여부.
        ok: bool,
        amount: String,
        pay_to: String,
        resource: String,
        /// 정산 증빙 헤더 원문(base64).
        settlement: String,
        /// 판매자 증빙에 기재된 정산 tx 해시와 익스플로러 링크(온체인 미검증).
        settlement_tx: String,
        settlement_explorer: String,
        body: FetchedBody,
    },
}

/// 결제 상태(정산 완료).
pub const PAYMENT_CONFIRMED: &str = "confirmed";
/// 결제 상태(정산 여부 불명 — 재시도 시 이중 결제 위험).
pub const PAYMENT_UNKNOWN: &str = "unknown";
/// 결제 상태(미결제 확정 — 재시도 안전).
pub const PAYMENT_NONE: &str = "none";

impl X402Outcome {
    /// 결과의 결제 상태를 반환한다(MCP·CLI 공통 판정).
    pub fn payment_state(&self) -> &'static str {
        match self {
            X402Outcome::NotPaid { .. } | X402Outcome::Declined { .. } => PAYMENT_NONE,
            // 서명된 인가가 서버에 도달했을 수 있으므로 미결제로 접지 않는다.
            X402Outcome::PaidNoContent { .. } => PAYMENT_UNKNOWN,
            // 2xx 정산 성공만 confirmed, 거절·실패 응답은 정산 여부를 단정할 수 없어 unknown.
            X402Outcome::Paid { ok, .. } => {
                if *ok {
                    PAYMENT_CONFIRMED
                } else {
                    PAYMENT_UNKNOWN
                }
            }
        }
    }

    /// 하위 호환용 `paid` 플래그(`payment != "none"`, 즉 미결제 확정이 아닐 때 true).
    pub fn paid(&self) -> bool {
        self.payment_state() != PAYMENT_NONE
    }
    /// MCP·CLI 공통 JSON 표현을 생성한다.
    pub fn to_json(&self) -> serde_json::Value {
        let paid = self.paid();
        let payment = self.payment_state();
        let mut v = match self {
            X402Outcome::NotPaid { http_status, body } => serde_json::json!({
                "paid": paid, "payment": payment, "status": "ok",
                "http_status": http_status, "body": body.text,
            }),
            X402Outcome::Declined { status, detail } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": status,   // rejected | failed
                "detail": detail,
            }),
            // 기존 JSON 소비자 호환을 위해 `tx`·`explorer`는 빈 문자열을 유지한다.
            X402Outcome::PaidNoContent { reason, notice } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": reason,   // unknown
                "tx": "", "explorer": "",
                "notice": notice,
            }),
            X402Outcome::Paid {
                notice,
                http_status,
                ok,
                amount,
                pay_to,
                resource,
                settlement,
                settlement_tx,
                settlement_explorer,
                body,
            } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": if *ok { "ok" } else { "settlement_failed" },
                "http_status": http_status,
                "amount": amount,
                "asset": "USDC",
                "pay_to": pay_to,
                "resource": resource,
                // 기존 JSON 호환용 빈 문자열(판매자 보고 tx는 `settlement_tx`).
                "tx": "",
                "explorer": "",
                "settlement": settlement,   // 정산 증빙(base64)
                // 판매자 증빙의 정산 tx(온체인 미검증).
                "settlement_tx": settlement_tx,
                "settlement_explorer": settlement_explorer,
                "notice": notice,
                "body": body.text,
            }),
        };
        // 본문이 있는 결과에 한해 비어 있지 않은 메타 필드를 추가한다.
        if let Some(b) = self.body() {
            if !b.content_type.is_empty() {
                v["content_type"] = serde_json::json!(b.content_type);
            }
            if !b.saved_file.is_empty() {
                v["saved_file"] = serde_json::json!(b.saved_file);
            }
            if !b.saving_file.is_empty() {
                v["saving_file"] = serde_json::json!(b.saving_file);
            }
        }
        v
    }

    /// 본문이 포함된 결과에서 `FetchedBody`를 반환한다.
    pub fn body(&self) -> Option<&FetchedBody> {
        match self {
            X402Outcome::NotPaid { body, .. } | X402Outcome::Paid { body, .. } => Some(body),
            _ => None,
        }
    }
}

/// x402 실행 결과와 선택적 ERC-8004 대조 결과.
pub struct X402Result {
    pub outcome: X402Outcome,
    /// 온체인 대조 결과(미요청 또는 조회 실패 시 None).
    pub agent: Option<AgentTrust>,
    /// 조회 미수행·실패 사유(조회 실패가 결제를 차단하지 않음).
    pub agent_note: String,
}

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

/// 판매자 정산 증빙에서 tx 해시와 익스플로러 링크를 생성한다(온체인 미검증).
/// 2xx·성공·유효한 tx 해시 형식일 때만 링크를 만들어 임의 URL 주입을 방지한다.
fn seller_settlement_link(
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
struct Delivery<'a> {
    sub: x402::Submission,
    /// 402를 반환한 최종 URL(리다이렉트 없이 이 URL에만 결제 헤더 전송).
    url: &'a str,
    /// 첫 요청과 동일한 요청 정의.
    request: &'a FetchRequest,
    /// 서명 인가 nonce(GUI 내역의 "signed" 항목과 정산 기록 매칭용).
    payment_nonce: Option<String>,
    /// 결제 체인의 익스플로러 tx URL 접두사.
    explorer_prefix: &'static str,
    /// 결제 시점 체인 ID(대기 중 체인 전환과 무관하게 해당 체인 정산 파일에 기록).
    chain_id: u64,
    amount: String,
    pay_to: String,
    resource: String,
}

/// 결제 헤더를 붙여 재요청하고 응답을 `X402Outcome`으로 변환한다.
async fn deliver(d: Delivery<'_>) -> Result<X402Outcome, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 결제는 HTTPS 또는 로컬 루프백 HTTP만 허용한다.
    #[test]
    fn payment_only_over_https_or_loopback() {
        let ok = |u: &str| payment_url_ok(&reqwest::Url::parse(u).unwrap());
        assert!(ok("https://api.exa.ai/search"));
        assert!(ok("http://localhost:4021/paid"));
        assert!(ok("http://127.0.0.1:8080/x"));
        assert!(ok("http://[::1]:8080/x"));
        assert!(ok("http://kadi.localhost/x"));
        assert!(!ok("http://api.example.com/paid"));
        assert!(!ok("http://10.0.0.5/paid"));
        assert!(!ok("http://localhost.evil.com/paid"));
        assert!(!ok("ftp://localhost/x"));
    }
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    /// 목 서버가 수신한 HTTP 요청.
    #[derive(Debug, Clone)]
    struct Seen {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    fn read_request(s: &mut TcpStream) -> Seen {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            let n = s.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break buf.len();
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or("").split_whitespace();
        let method = first.next().unwrap_or("").to_string();
        let path = first.next().unwrap_or("").to_string();
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let len: usize = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(0);
        let mut body = buf[head_end..].to_vec();
        while body.len() < len {
            let n = s.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        Seen {
            method,
            path,
            headers,
            body,
        }
    }

    /// 미리 정한 HTTP 응답 목록을 순서대로 반환하고 수신 요청을 채널로 전달하는 목 서버.
    fn spawn_mock(answers: Vec<String>) -> (String, std::sync::mpsc::Receiver<Seen>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for answer in answers {
                let Ok((mut s, _)) = listener.accept() else {
                    return;
                };
                let seen = read_request(&mut s);
                let _ = s.write_all(answer.as_bytes());
                let _ = s.flush();
                let _ = tx.send(seen);
            }
        });
        (base, rx)
    }

    fn http(status: &str, extra: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn sample_request() -> FetchRequest {
        FetchRequest::build(
            Some("POST"),
            &[("X-Client".into(), "kura-test".into())],
            Some(&serde_json::json!({"query": "결제한 바로 그 질문", "numResults": 3})),
        )
        .unwrap()
    }

    fn submission() -> x402::Submission {
        x402::Submission {
            header_name: "PAYMENT-SIGNATURE",
            value: "c2lnbmVk".into(),
            response_header: "PAYMENT-RESPONSE",
        }
    }

    /// 판매자 정산 tx는 2xx·성공·유효한 해시 형식일 때만 링크를 생성한다.
    #[test]
    fn seller_settlement_link_only_for_clean_success() {
        use base64::Engine;
        let enc = |v: serde_json::Value| base64::engine::general_purpose::STANDARD.encode(v.to_string());
        let h = format!("0x{}", "ab".repeat(32));
        let ok = enc(serde_json::json!({"success": true, "transaction": h}));
        let p = "https://basescan.org/tx/";
        assert_eq!(
            seller_settlement_link(true, &ok, p),
            (h.clone(), format!("{p}{h}"))
        );
        // success 필드 생략 시 성공으로 간주한다.
        let silent = enc(serde_json::json!({"txHash": h}));
        assert_eq!(seller_settlement_link(true, &silent, p).0, h);
        let none = (String::new(), String::new());
        // 비-2xx·실패·비정상 해시·손상 헤더는 빈 값 반환.
        assert_eq!(seller_settlement_link(false, &ok, p), none);
        let failed = enc(serde_json::json!({"success": false, "transaction": h}));
        assert_eq!(seller_settlement_link(true, &failed, p), none);
        let odd = enc(serde_json::json!({"success": true, "transaction": "https://evil.example/"}));
        assert_eq!(seller_settlement_link(true, &odd, p), none);
        assert_eq!(seller_settlement_link(true, "!!", p), none);
    }

    /// 결제 재요청이 첫 요청과 동일한 method·headers·body를 전송하는지 검증한다.
    #[tokio::test]
    async fn paid_retry_repeats_method_headers_and_body() {
        let (base, rx) = spawn_mock(vec![
            // 첫 요청은 200으로 받아 GUI 승인 단계 없이 송신 바이트만 검증한다.
            http("200 OK", "", r#"{"free":true}"#),
            http("200 OK", "", r#"{"results":[]}"#),
        ]);
        let url = format!("{base}/search");
        let request = sample_request();

        let first = run_x402(&url, &request, None, None).await.unwrap();
        assert!(matches!(
            first.outcome,
            X402Outcome::NotPaid {
                http_status: 200,
                ..
            }
        ));
        let probe = rx.recv().unwrap();

        let paid = deliver(Delivery {
            sub: submission(),
            url: &url,
            request: &request,
            payment_nonce: None,
            explorer_prefix: "https://x/tx/",
            chain_id: 84532,
            amount: "0.007".into(),
            pay_to: "0xabc".into(),
            resource: url.clone(),
        })
        .await
        .unwrap();
        assert!(matches!(paid, X402Outcome::Paid { ok: true, .. }));
        let retry = rx.recv().unwrap();

        assert_eq!(probe.method, "POST");
        assert_eq!(retry.method, probe.method);
        assert_eq!(retry.path, probe.path);
        assert_eq!(retry.body, probe.body);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&retry.body).unwrap(),
            serde_json::json!({"query": "결제한 바로 그 질문", "numResults": 3})
        );
        for h in ["x-client", "content-type"] {
            assert!(probe.header(h).is_some(), "첫 요청에 {h} 가 없다");
            assert_eq!(retry.header(h), probe.header(h), "{h} 가 갈렸다");
        }
        // 결제 헤더만 추가된다.
        assert_eq!(probe.header("payment-signature"), None);
        assert_eq!(retry.header("payment-signature"), Some("c2lnbmVk"));
    }

    /// 결제 재요청은 리다이렉트를 따라가지 않아 결제 헤더가 타 호스트로 유출되지 않는다.
    #[tokio::test]
    async fn paid_retry_does_not_follow_redirects() {
        let (elsewhere, other_rx) = spawn_mock(vec![http("200 OK", "", "{}")]);
        let (base, rx) = spawn_mock(vec![http(
            "302 Found",
            &format!("Location: {elsewhere}/steal\r\n"),
            "",
        )]);
        let url = format!("{base}/search");
        let out = deliver(Delivery {
            sub: submission(),
            url: &url,
            request: &sample_request(),
            payment_nonce: None,
            explorer_prefix: "https://x/tx/",
            chain_id: 84532,
            amount: "0.007".into(),
            pay_to: "0xabc".into(),
            resource: url.clone(),
        })
        .await
        .unwrap();
        assert!(matches!(
            out,
            X402Outcome::Paid {
                http_status: 302,
                ok: false,
                ..
            }
        ));
        assert_eq!(
            rx.recv().unwrap().header("payment-signature"),
            Some("c2lnbmVk")
        );
        assert!(
            other_rx
                .recv_timeout(std::time::Duration::from_millis(300))
                .is_err(),
            "리다이렉트를 따라가 결제 헤더가 다른 곳으로 갔다"
        );
    }

    /// 결제 후 응답 본문이 중간에 끊기면 부분 본문을 보존하고 재결제 경고 `notice`를 포함한다.
    #[tokio::test]
    async fn paid_response_cut_short_is_not_plain_success() {
        // Content-Length(100)보다 적은 10바이트만 전송 후 종료.
        let (base, _rx) = spawn_mock(vec![
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"part\":1,".to_string(),
        ]);
        let url = format!("{base}/gen");
        let out = deliver(Delivery {
            sub: submission(),
            url: &url,
            request: &sample_request(),
            payment_nonce: None,
            explorer_prefix: "https://x/tx/",
            chain_id: 84532,
            amount: "0.03".into(),
            pay_to: "0xabc".into(),
            resource: url.clone(),
        })
        .await
        .unwrap();
        let X402Outcome::Paid { notice, body, .. } = &out else {
            panic!("Paid 가 아니다");
        };
        assert!(body.incomplete);
        assert!(body.text.starts_with("{\"part\":1,"), "{}", body.text);
        assert!(!notice.is_empty());
        assert_eq!(out.to_json()["notice"], *notice);
    }

    /// 상대 경로 Location을 절대 URL로 안내하고 304는 리다이렉트로 차단하지 않는다.
    #[tokio::test]
    async fn probe_redirect_location_is_resolved() {
        let (base, _rx) = spawn_mock(vec![http(
            "308 Permanent Redirect",
            "Location: /v2/search\r\n",
            "",
        )]);
        let err = match run_x402(&format!("{base}/search"), &sample_request(), None, None).await {
            Err(e) => e,
            Ok(_) => panic!("리다이렉트를 따라갔다"),
        };
        assert!(err.contains(&format!("{base}/v2/search")), "{err}");

        let (base, _rx) = spawn_mock(vec![http("304 Not Modified", "", "")]);
        let out = run_x402(&format!("{base}/x"), &sample_request(), None, None)
            .await
            .unwrap();
        assert!(matches!(
            out.outcome,
            X402Outcome::NotPaid {
                http_status: 304,
                ..
            }
        ));
    }

    /// method·headers·body가 있는 첫 요청은 리다이렉트에서 중단하고 결제하지 않는다.
    #[tokio::test]
    async fn probe_with_body_stops_at_redirect() {
        let (elsewhere, other_rx) = spawn_mock(vec![http("200 OK", "", "{}")]);
        let (base, _rx) = spawn_mock(vec![http(
            "301 Moved Permanently",
            &format!("Location: {elsewhere}/new\r\n"),
            "",
        )]);
        let err = match run_x402(&format!("{base}/old"), &sample_request(), None, None).await {
            Err(e) => e,
            Ok(_) => panic!("리다이렉트를 따라갔다"),
        };
        assert!(err.contains(&format!("{elsewhere}/new")), "{err}");
        assert!(other_rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err());
    }

    fn no_content(reason: &str) -> X402Outcome {
        X402Outcome::PaidNoContent {
            reason: reason.into(),
            notice: "n".into(),
        }
    }

    fn paid(ok: bool) -> X402Outcome {
        X402Outcome::Paid {
            notice: String::new(),
            http_status: if ok { 200 } else { 402 },
            ok,
            amount: "0.01".into(),
            pay_to: "0xabc".into(),
            resource: "https://ex.com/a".into(),
            settlement: String::new(),
            settlement_tx: String::new(),
            settlement_explorer: String::new(),
            body: FetchedBody::default(),
        }
    }

    /// 모든 `X402Outcome` 배리언트의 `payment_state`·`paid`·JSON 호환 필드를 검증한다.
    #[test]
    fn payment_state_table() {
        let cases: Vec<(X402Outcome, &str)> = vec![
            (
                X402Outcome::NotPaid {
                    http_status: 200,
                    body: FetchedBody::default(),
                },
                PAYMENT_NONE,
            ),
            (
                X402Outcome::Declined {
                    status: "rejected".into(),
                    detail: String::new(),
                },
                PAYMENT_NONE,
            ),
            (no_content("unknown"), PAYMENT_UNKNOWN),
            (no_content("someday-new"), PAYMENT_UNKNOWN), // 미정의 사유는 unknown 유지
            (paid(true), PAYMENT_CONFIRMED),              // 정산 성공
            (paid(false), PAYMENT_UNKNOWN),               // 정산 거절·실패
        ];
        for (o, want) in &cases {
            assert_eq!(o.payment_state(), *want, "{}", o.to_json());
            // 하위 호환 `paid`는 `payment != "none"`과 같다.
            assert_eq!(o.paid(), *want != PAYMENT_NONE);
            assert_eq!(o.to_json()["payment"], *want);
            assert_eq!(o.to_json()["paid"], *want != PAYMENT_NONE);
        }
        // 기존 JSON 호환 필드(`tx`, `explorer`)는 빈 문자열 유지.
        for o in [no_content("unknown"), paid(true), paid(false)] {
            let j = o.to_json();
            assert_eq!(j["tx"], "");
            assert_eq!(j["explorer"], "");
        }
    }
}
