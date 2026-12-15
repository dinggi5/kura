// 어댑터 공통 결제 흐름 — MCP(main.rs)와 CLI(bin/kura.rs)가 같은 로직을 공유한다.
//
// 결제·x402 의 보안 민감한 부분(리다이렉트 가드·single-flight·정산 게이팅·승인 대기)을 여기 한 곳에
// 모은다. 두 어댑터가 각자 구현하면 한쪽만 고쳐져 보안이 갈라질 위험이 있다 → 하나의 진실.
//
// 비번은 절대 여기로 들어오지 않는다. 이 모듈은 GUI 에 "요청"만 하고, 서명·전송은 GUI 가
// 사람 승인을 받아 수행한다(payment.rs 의 파일 IPC). 한도·긴급잠금·화이트리스트도 GUI 가 강제한다.

use crate::chain::active_chain;
use crate::erc8004::{self, AgentTrust};
use crate::fetch::{self, FetchRequest, FetchedBody};
use crate::{payment, x402};
use crate::{tf, ts};

/// 402 응답 본문 상한(바이트) — 외부 서버가 거대 본문으로 어댑터 메모리를 채우지 못하게 스트리밍으로 끊는다.
/// 콘텐츠 응답의 상한은 `fetch::MAX_RESPONSE_BYTES`.
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// 최초 probe 용 HTTP 클라이언트 — 리다이렉트를 따라간다(결제 헤더가 없어 유출 위험 없음 —
/// "리다이렉트 후 402" 같은 정상 케이스를 깨지 않게). 요청당 30초 타임아웃.
/// **인자 없는 GET 일 때만** 쓴다 — method·headers·body 가 있으면 첫 요청도 리다이렉트를 따라가지 않는다
/// (301/302 는 POST 를 GET 으로 바꾸고 body 를 버리며, 호출자 헤더는 다른 호스트로도 따라간다).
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

/// 결제 재요청 전용 — **리다이렉트를 따라가지 않는다**(`Policy::none`). PAYMENT-SIGNATURE/X-PAYMENT
/// (서명된 EIP-3009 인가)는 reqwest 의 cross-host 민감 헤더 제거 대상이 아니라, 리다이렉트를 따라가면
/// 다른 origin 으로 서명이 유출될 수 있다 → 402 를 낸 바로 그 최종 URL 에만 결제 헤더를 보낸다.
fn http_client_no_redirect() -> Result<reqwest::Client, String> {
    http_client_no_redirect_for(HTTP_TIMEOUT)
}

/// 요청당 시간 상한(기본, 첫 요청용).
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 결제 재요청 시간 상한 — 이미지 생성처럼 응답까지 수십 초 걸리는 유료 API 가 있다.
/// 30초에 끊으면 페이실리테이터는 정산했는데 콘텐츠는 못 받는다.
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

/// 결제 헤더를 실어도 되는 주소인가 — https, 또는 이 컴퓨터 안의 개발 서버(localhost·루프백 IP)만.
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

/// 결제(송금) 요청 결과 — 사람 승인 팝업에서 사용자가 응답한 결과.
pub struct PayOutcome {
    /// approved | rejected | failed.
    pub status: String,
    pub tx_hash: String,
    pub detail: String,
    /// tx 해시가 있을 때의 익스플로러 링크(없으면 빈 문자열).
    pub explorer: String,
    /// ERC-8004 대조 결과 (번호를 준 경우에만). 승인 창에도 같은 값이 붙는다.
    pub agent: Option<AgentTrust>,
    /// 조회를 못 한 이유(꺼짐·읽기 실패). 빈 문자열 = 할 말 없음.
    pub agent_note: String,
}

/// 승인 창을 띄울 수 없을 때의 안내. **하트비트가 없는 이유는 하나가 아니다.**
///
/// GUI 는 지갑이 아직 없으면(첫 실행·평문 마이그레이션 대기) 하트비트를 **일부러 안 찍는다**
/// (`src-tauri/src/ipc.rs` watchdog: `!needs_setup()` 일 때만 찍는다 — 승인할 사람이 없는데
/// 살아 있다고 하면 MCP 가 요청을 두고 5분을 조용히 기다린다). 그래서 `app_alive()==false` 는
/// 「앱이 꺼짐」이거나 「앱은 켜져 있는데 지갑이 없음」이다. 둘을 한 문구로 뭉치면 사용자가
/// **이미 켜져 있는 앱을 다시 켜려 한다**. 지갑 파일 상태로 갈라서 안내한다.
fn app_unavailable() -> String {
    // 앱은 떠 있는데 화면만 죽은 경우 — 켜라고 하면 안 된다(이미 켜져 있다). 다시 시작해야 한다.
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
        // 지갑은 있는데 하트비트가 없다 = 앱이 꺼져 있다. 상태를 못 읽는 경우도 여기로 —
        // 「앱을 켜라」가 둘 다에 맞는 안내다(지갑 파일은 앱이 만든다).
        _ => ts!(
            "지갑 앱이 실행 중이 아니에요. 앱을 켠 뒤 다시 시도하세요.",
            "The wallet app isn't running. Open it and try again."
        )
        .to_string(),
    }
}

/// 결제(송금)를 사용자에게 요청한다. 앱이 켜져 있고 대기 중인 요청이 없어야 한다.
/// 토큰 검증 → 앱 생존/single-flight 확인 → 요청 파일 작성 → 최대 5분 승인 대기.
///
/// `Err` = 요청 자체를 띄울 수 없음(잘못된 토큰·앱 꺼짐·이미 대기 중·시간 초과).
/// `Ok`  = 사용자가 응답함(status 가 approved/rejected/failed 중 하나).
///
/// `on_pending` 은 **요청 파일을 실제로 쓴 직후** 한 번 불린다 — 여기서부터가 진짜 대기 구간이다.
/// CLI 가 「승인을 기다리는 중…」을 이 콜백에서 찍는다: 예전엔 호출 **전에** 찍어서, 토큰 오류나
/// 앱 꺼짐으로 요청이 나가지도 않았는데 기다린다고 말했다. 검사를 CLI 에 복사하면
/// 두 벌이 갈라지므로, 판단은 여기 한 곳에 두고 **시점만** 넘긴다.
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
    // 앱이 안 켜져 있으면 승인할 사람이 없다 → 깨워 보고, 그래도 없으면 즉시 안내(5분 대기 안 함).
    if !payment::ensure_app_alive().await {
        return Err(app_unavailable());
    }
    // single-flight: 이미 대기 중인 요청이 있으면 거절.
    if payment::has_pending() {
        return Err(ts!(
            "이미 승인 대기 중인 결제가 있어요. 먼저 처리한 뒤 다시 요청하세요.",
            "A payment is already waiting for approval. Let the user handle it, then ask again."
        )
        .into());
    }

    // ERC-8004 대조 — AI 가 번호를 준 경우에만. x402 와 달리 **도메인 앵커가 없다**
    // (요청 URL 이라는 게 없으니 domain_check 는 늘 "unknown"). 남는 건 「받는 주소 ↔ 등록 지갑」
    // 하나뿐인데, 그 값은 **비대칭**이다:
    //   · 일치 = 안전의 증거가 아니다(등록은 무허가라 공격자도 자기 주소로 등록한다) → 승인 창은
    //     회색 꼬리말 한 마디로만 붙인다. 「신호 가치가 약하다」고 안 붙인 이유가 이것.
    //   · 불일치 = 값이 있다. AI 가 「에이전트 42에게」라고 해 놓고 주소가 42의 등록 지갑과 다르면
    //     **주소 바꿔치기 정황**이다 → 호박색 경고 + `agent_contradicts` 가 자율 승인도 막는다.
    // 그래서 「일치를 자랑하려고」가 아니라 **「불일치를 잡으려고」** 붙인다.
    // 여기서 실패해도 결제는 계속된다 — 조회는 판단 재료 하나이지 결제의 전제가 아니다.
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
        // 대조 상대는 받는 주소뿐 — 리소스 URL 이 없으므로 빈 문자열을 넘긴다(도메인 = 모름).
        Some(id) => match erc8004::lookup(id).await {
            Ok(rec) => Some(erc8004::trust_from(&rec, to.trim(), "")),
            Err(e) => {
                agent_note = e;
                None
            }
        },
    };

    // 조회가 최대 10초를 먹을 수 있어 위 확인이 낡았을 수 있다 → 쓰기 직전에 한 번 더 본다
    // (x402 경로와 같은 이유 — 승인할 UI 가 없는데 요청만 남기면 5분을 헛기다린다).
    if agent_id.is_some() && !payment::app_alive() {
        return Err(app_unavailable());
    }
    // 요청에 실린 대조 = 응답에 실리는 대조. 조회 도중 사용자가 네트워크를
    // 바꿨으면 write 쪽이 대조를 버리는데, 여기서 필터 전 값을 돌려주면 **승인 창에도 안 뜬 대조**를
    // AI 에게 사실처럼 말하게 된다.
    // 탐색기 링크는 **요청에 각인한 체인**의 것이어야 한다 — 승인을 기다린 최대 5분 뒤의
    // 활성 체인으로 만들면, 그새 사용자가 네트워크를 바꿨을 때 거래가 없는 체인의 링크가 나갔다.
    // 작성기 직전에 따로 읽어도 두 읽기 사이 전환으로 갈린다 → 작성기가 각인한 그 체인의 주소를 받는다.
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
        // None = **아무것도 안 나갔을 때만** — 요청은 await_result 가 이미 거뒀다.
        // 사람이 승인해 전송 중이었으면 None 이 아니라 status "unknown" 결과가 온다.
        None => Err(ts!(
            "승인 시간 초과(5분). 사용자가 응답하지 않았어요.",
            "Approval timed out after 5 minutes — the user didn't respond."
        )
        .into()),
    }
}

/// x402 리소스 가져오기 결과.
// 호출마다 하나 만들어 바로 JSON 으로 내보내는 값이라 갈래 크기 차이는 상관없다.
#[allow(clippy::large_enum_variant)]
pub enum X402Outcome {
    /// 402 가 아니었다 — 결제 불필요, 본문 그대로.
    NotPaid { http_status: u16, body: FetchedBody },
    /// 결제가 필요했지만 사용자가 승인하지 않았다(rejected | failed).
    Declined { status: String, detail: String },
    /// 🔴 **서명한 인가를 보냈는데 응답을 받지 못했다** (정산 여부 불명).
    /// 이걸 `Declined`(안 냈다)나 `Err`(진행 불가)로 뭉치면 AI 가 새 nonce 로 **다시 결제한다**.
    PaidNoContent {
        /// "unknown" (연결 뒤 응답을 못 받음 — 서버가 이미 정산했을 수 있음).
        reason: String,
        notice: String,
    },
    /// 결제 헤더를 보내고 서버 응답을 받았다.
    Paid {
        /// **재시도하면 안 된다**는 말이 필요할 때만 채워진다(저장 실패·응답 끊김).
        /// 빈 값 = 할 말 없음.
        notice: String,
        http_status: u16,
        /// 2xx(정산 성공) 여부. false 면 결제 헤더는 보냈으나 정산 단계에서 실패.
        ok: bool,
        amount: String,
        pay_to: String,
        resource: String,
        /// 정산 증빙 헤더(base64). 없으면 빈 문자열.
        settlement: String,
        /// 판매자가 정산 증빙에 적은 tx 와 그 탐색기 링크 — 지갑이 체인에서 확인한 값이 아니다.
        settlement_tx: String,
        settlement_explorer: String,
        body: FetchedBody,
    },
}

/// 돈의 행방 세 갈래. `paid` 한 비트로는 「확실히 나갔다」와 「나갔을 수 있다」가
/// 한 덩이였다 — 서버가 402/500 을 돌려준 경우(페이실리테이터가 정산했는지 이 응답만으론
/// 모른다)를 `false` 로 바꾸면 「정직한 실패 = 이중 결제」가 된다.
pub const PAYMENT_CONFIRMED: &str = "confirmed";
/// 나갔을 수 있다 — **재시도하면 두 번 나갈 수 있다.** 사람에게 알리고 확인한다.
pub const PAYMENT_UNKNOWN: &str = "unknown";
/// 확실히 아무것도 안 나갔다 — 재시도해도 된다.
pub const PAYMENT_NONE: &str = "none";

impl X402Outcome {
    /// 이 결과에서 돈이 어떻게 됐는가 — **MCP 와 CLI 가 이 함수 하나를 쓴다**(같은 규칙을 두 벌로
    /// 두면 한쪽이 뒤처진다).
    pub fn payment_state(&self) -> &'static str {
        match self {
            X402Outcome::NotPaid { .. } | X402Outcome::Declined { .. } => PAYMENT_NONE,
            // 서명한 인가가 서버에 닿았을 수 있다 — 「안 나감」으로 접으면 재시도를 부른다.
            X402Outcome::PaidNoContent { .. } => PAYMENT_UNKNOWN,
            // 정산 성공(2xx) → 나갔다. 서버가 거절했으면 페이실리테이터가 정산했는지 모른다.
            X402Outcome::Paid { ok, .. } => {
                if *ok {
                    PAYMENT_CONFIRMED
                } else {
                    PAYMENT_UNKNOWN
                }
            }
        }
    }

    /// 예전 `paid` 필드 — **「안 나갔다고 단정할 수 없다」** 면 true(= 그냥 재시도하지 말라). 호환용으로 남긴다.
    pub fn paid(&self) -> bool {
        self.payment_state() != PAYMENT_NONE
    }
    /// MCP·CLI 가 AI/자동화에 내보내는 JSON — **한 곳에서 만든다**.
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
            // 🔴 서명한 결제 인가를 보냈는데 응답을 못 받았다 — 정산 여부 불명.
            // tx·explorer 는 기존 JSON 소비자 호환을 위해 빈 문자열로 유지한다.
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
                // 기존 JSON 소비자 호환을 위해 빈 문자열로 유지한다(판매자 보고 tx 는 settlement_tx).
                "tx": "",
                "explorer": "",
                "settlement": settlement,   // PAYMENT-RESPONSE / X-PAYMENT-RESPONSE (base64) — 정산 증빙
                // 판매자가 증빙에 적은 정산 tx — 성공일 때만. 지갑이 확인한 값은 아니다.
                "settlement_tx": settlement_tx,
                "settlement_explorer": settlement_explorer,
                "notice": notice,
                "body": body.text,
            }),
        };
        // 받은 응답의 종류와 저장 위치 — 본문이 있는 갈래에만, 값이 있을 때만 싣는다.
        if let Some(b) = self.body() {
            if !b.content_type.is_empty() {
                v["content_type"] = serde_json::json!(b.content_type);
            }
            if !b.saved_file.is_empty() {
                v["saved_file"] = serde_json::json!(b.saved_file);
            }
            // 저장이 늦어 결과가 먼저 나갔다 — 파일은 뒤에 이 경로에 생긴다.
            if !b.saving_file.is_empty() {
                v["saving_file"] = serde_json::json!(b.saving_file);
            }
        }
        v
    }

    /// 받은 응답(본문이 있는 갈래만).
    pub fn body(&self) -> Option<&FetchedBody> {
        match self {
            X402Outcome::NotPaid { body, .. } | X402Outcome::Paid { body, .. } => Some(body),
            _ => None,
        }
    }
}

/// x402 실행 결과 + (요청했다면) ERC-8004 대조 결과.
///
/// 대조를 결과에 함께 싣는 이유: 승인 창의 사람과 **AI 가 같은 사실을 본다**. AI 는 이걸 읽고
/// "주소가 기재와 다르니 결제를 접겠다"는 판단을 스스로 할 수 있고, 사람은 창에서 같은 줄을 본다.
pub struct X402Result {
    pub outcome: X402Outcome,
    /// 온체인 대조 결과. 번호를 안 줬거나 조회를 못 했으면 None.
    pub agent: Option<AgentTrust>,
    /// 조회를 못 한 이유(꺼짐·레지스트리 없는 체인·RPC 실패). **결제 흐름은 막지 않는다** —
    /// 신원 조회 실패로 결제가 죽으면, 조회를 켠 순간 앱이 더 잘 깨지는 셈이 된다.
    pub agent_note: String,
}

/// x402 유료 리소스를 가져온다. GET → 402 면 결제 요구 파싱 → GUI 승인(서명) → 결제 헤더로 재요청.
///
/// `memo` = 호출자가 준 결제 사유(없으면 서버 설명으로 폴백). `agent_id` = AI 가 알아낸 상대의
/// ERC-8004 에이전트 번호(선택) — 주면 온체인 기록과 대조해 승인 창에 사실 한 줄이 붙는다.
/// `request` = 보낼 method·headers·body. **첫 요청과 결제 재요청이 이 값 하나를 쓴다.**
/// `Err` = 진행 불가(요청/파싱 실패·앱 꺼짐·대기 중·시간 초과·서명 누락·재요청 실패).
pub async fn run_x402(
    url: &str,
    request: &FetchRequest,
    memo: Option<&str>,
    agent_id: Option<u64>,
) -> Result<X402Result, String> {
    let url = url.trim().to_string();
    // 인자 없는 GET 만 예전처럼 리다이렉트를 따라간다(위 `http_client` 주석).
    let follow = request.is_plain_get();
    let client = if follow {
        http_client()?
    } else {
        http_client_no_redirect()?
    };

    // 1) 먼저 그냥 보내 본다. 402가 아니면 결제 불필요 → 본문 그대로 반환.
    let resp = request
        .apply(&client, &url)
        .send()
        .await
        .map_err(|e| tf!("요청 실패: {e}", "The request failed: {e}"))?;
    let http_status = resp.status().as_u16();
    if !follow && matches!(http_status, 301 | 302 | 303 | 307 | 308) {
        // 상대 경로면 요청한 주소 기준으로 풀어서 알려 준다.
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
        // 결제가 없으면 대조할 결제도 없다 — 조회를 아예 하지 않는다(불필요한 RPC 0).
        return Ok(X402Result {
            outcome: X402Outcome::NotPaid { http_status, body },
            agent: None,
            agent_note: String::new(),
        });
    }

    // probe 가 리다이렉트를 따라갔을 수 있으니 402 를 실제로 낸 "최종" URL 을 잡아둔다 —
    // 결제 재요청(서명 헤더 포함)은 이 최종 URL 에만 보낸다(원본 URL 로 보내면 다시 리다이렉트).
    let final_url = resp.url().clone();
    // 🔴 **평문 HTTP 로는 결제하지 않는다**. 결제 헤더(서명된 인가)·호출자 헤더·본문이 그대로
    // 보이고 바뀔 수 있다 — EIP-3009 인가는 받는 사람·금액만 묶고 method·본문은 안 묶어서, 중간자가 인가를 먼저 써 버리거나
    // 다른 걸 사게 만들 수 있다. HTTPS → HTTP 로 내려간 리다이렉트도 여기서 걸린다(최종 주소를 본다). 로컬 개발 서버만 예외.
    if !payment_url_ok(&final_url) {
        return Err(tf!(
            "이 주소는 암호화되지 않은 http 라 결제하지 않았어요: {}",
            "Not paying over unencrypted http: {}",
            final_url
        ));
    }

    // 2) 결제 요구 파싱 → 우리가 처리 가능한 요구 선택.
    // V2는 요구가 `payment-required` 헤더(base64)에, V1은 본문에 온다. 본문을 소비하기 전에 헤더 먼저.
    let pr_header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    // 402 본문도 스트리밍 상한으로 읽는다(Content-Length 없는 거대 응답 차단). 잘렸으면 = 비정상.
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
    // 체인을 **한 번** 읽어 고르기·대조·요청 각인을 모두 그 값으로 한다.
    let picked = active_chain();
    let req = x402::pick_requirement_for(&required, &picked)?;
    // 🔴 **요구를 고른 그 순간의 체인을 붙잡는다**. `pick_requirement_for` 는 활성
    // 체인으로 고르는데, 아래 ERC-8004 조회가 최대 10초를 먹는다 — 그 사이 사용자가 네트워크를
    // 바꾸면 요청 작성기가 바뀐 체인을 각인하게 된다. 아래에서 다시 대조한다.
    let picked_chain = picked.chain_id;
    let picked_explorer = picked.explorer_tx_prefix;
    let amount_usdc = x402::base_units_to_usdc(&req.amount)?;
    // 🔴 승인 창·내역·알림에 보이는 리소스 URL은 **우리가 실제로 요청한 최종 URL**이다.
    // 예전엔 402 응답이 주장한 `resource` 문자열을 우선 썼다 — 그러면 evil.example 이
    // `resource: "https://api.trusted.io/x"` 라고 적어 두는 것만으로 **사람이 보는 창에 신뢰
    // 도메인이 뜬다**(비번을 넣는 판단 근거가 공격자가 쓴 문자열이 된다). ERC-8004
    // 도메인 대조만 final_url 로 옮겼고 **표시는 주장값 그대로 남아** 있었다 — 같은 창에서 위쪽
    // URL(주장)과 아래쪽 경고의 「실제 요청 주소」(final_url)가 서로 다를 수 있었다.
    // 서버의 주장은 프로토콜 제출(V2 raw 에코)에만 쓰고, 사람에게는 보여주지 않는다.
    let resource = final_url.to_string();
    // 팝업에 보일 사유: 호출자 memo > 서버 description(V1 요구별/V2 최상위) > 빈 값.
    let memo = memo
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            let d = required.description(&req);
            (!d.is_empty()).then_some(d)
        })
        .unwrap_or_default();

    // 3) 승인할 앱이 켜져 있는지 + single-flight. **조회보다 먼저** 본다 — 어차피 못 띄울
    // 요청이면 레지스트리를 4번 읽어 봐야 결과를 버릴 뿐이고, 느린 RPC 만큼 즉시 줘야 할
    // 안내가 늦어진다. 꺼져 있으면 먼저 깨운다.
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

    // 4) ERC-8004 대조 — AI 가 번호를 준 경우에만. **여기서 실패해도 결제는 계속된다**:
    // 조회는 판단 재료를 하나 더 얹는 일이지 결제의 전제조건이 아니다. 못 읽으면 줄이 안 붙고,
    // 사용자는 예전과 똑같은 승인 창을 본다.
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
        // 🔴 대조 상대는 서버가 주장한 `resource` 가 **아니라** `final_url` 이다.
        // 공격자의 주장을 레지스트리와 맞춰 보면 검사 의미가 사라진다. 우리가 서명한 결제 헤더를
        // 실제로 받는 곳이 final_url 이다. (지금은 표시용 `resource` 도 같은 값이다.)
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

    // 5) GUI에 서명 요청 → 사람 승인 → 서명 페이로드 수신.
    // 조회가 최대 10초를 먹을 수 있어 3)의 확인이 낡았을 수 있다 → 쓰기 직전에 한 번 더 본다.
    // 승인할 UI 가 없는데 요청만 남기면 5분을 헛기다린다.
    if !payment::app_alive() {
        return Err(app_unavailable());
    }
    // 요청을 쓰기 직전에 **고를 때의 체인 그대로인지** 본다(위 각주). 바뀌었으면 아직 아무것도
    // 안 썼으니 여기서 멈추는 게 답이다 — 다시 부르면 새 체인의 챌린지로 처음부터 간다.
    if active_chain().chain_id != picked_chain {
        return Err(ts!(
            "결제를 준비하는 사이 네트워크가 바뀌었어요. 아무것도 결제하지 않았습니다 — 다시 시도하세요.",
            "The network changed while this payment was being prepared. Nothing was paid — try again."
        )
        .into());
    }
    // 여기도 같은 규칙 — 요청에 실린 대조만 결과로 돌려준다.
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
        // 아무것도 안 나갔다(요청은 await_result 가 거뒀다). 서명 중이었으면 여기가 아니라 "unknown" 이 온다.
        None => {
            return Err(ts!(
                "승인 시간 초과(5분). 사용자가 응답하지 않았어요.",
                "Approval timed out after 5 minutes — the user didn't respond."
            )
            .into());
        }
    };
    // GUI 가 서명을 끝내기 전에 우리가 기다림을 접었다 → 서명은 **서버로 가지 않는다**(보낼
    // 사람이 우리뿐이다). 그러니 이건 「아무것도 안 나감」이다 — 불명으로 말하면 살 수 있는 걸 못 사게 막는다.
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
    // V2면 PAYMENT-SIGNATURE(+ resource/accepted 에코), V1이면 X-PAYMENT. 정산 응답 헤더 이름도 버전별.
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

/// 판매자가 정산 증빙에 적은 tx 와 탐색기 링크. 지갑이 체인에서 확인한 값이 아니라 **판매자 주장**이다.
/// 2xx·`success` 가 거짓이 아님·tx 해시 꼴일 때만 링크로 만든다 — 아무 문자열이나 링크로 만들면 판매자가 고른 주소로 사람을 보내게 된다.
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

/// 결제 제출물 하나를 보낼 때 필요한 것 — `deliver` 의 인자.
struct Delivery<'a> {
    sub: x402::Submission,
    /// 402 를 실제로 낸 최종 URL — 결제 헤더는 여기에만, 리다이렉트를 따라가지 않고 보낸다.
    url: &'a str,
    /// 첫 요청과 같은 method·headers·body — 서명한 결제와 다른 걸 사지 않게.
    request: &'a FetchRequest,
    /// 서명한 인가의 nonce(정산 기록을 GUI 내역의 "signed" 항목과 잇는다). 테스트에선 None.
    payment_nonce: Option<String>,
    /// 결제한 체인의 탐색기 tx 링크 앞부분 — 판매자 정산 tx 를 링크로 만들 때.
    explorer_prefix: &'static str,
    /// 결제한 체인 — 정산 기록 파일을 고른다. 응답을 기다리는 사이 활성 체인이 바뀔 수 있다.
    chain_id: u64,
    amount: String,
    pay_to: String,
    resource: String,
}

/// 결제 제출물을 보내고 응답을 결과로 만든다.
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
    // 결제 헤더(서명된 인가)는 리다이렉트를 따라가지 않는 클라이언트로 최종 URL 에만 보낸다.
    let pay_client = http_client_no_redirect_for(PAID_SIGNED_TIMEOUT)?;
    // 첫 요청과 **같은 조립 함수**로 만들고 결제 헤더만 얹는다.
    let paid_resp = match request
        .apply(&pay_client, url)
        .header(sub.header_name, &sub.value)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = tf!("결제 재요청 실패: {e}", "The paid re-request failed: {e}");
            // 🔴 **연결이 한 번 붙었으면 「안 냈다」가 아니다**.
            // 서명된 인가는 헤더에 실려 **이미 서버에 닿았을 수 있고**, 서버·페이실리테이터는 응답을 보내기 전에
            // 정산할 수 있다. 여기서 평범한 `Err` 를 돌리면 AI 는 다시 부르고 **새 nonce 로 두 번째 인가**를
            // 받는다 — 둘 다 정산될 수 있다. 연결 자체가 안 됐을 때(`is_connect`)만 확실히 아무것도 안 갔다.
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

    // 정산 tx 해시를 뽑아 GUI 내역에 반영되도록 기록(nonce 로 "signed" 항목과 매칭).
    // **2xx(실제 정산 성공) 응답일 때만** 기록한다 — 비-2xx 응답에 위조 PAYMENT-RESPONSE 헤더를
    // 실어 보내 GUI 내역을 가짜 "정산됨"으로 오염시키는 걸 막는다.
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

    // 🔴 2xx 인데 정산 증빙이 `success:false` 라고 말하면 「정산 성공」이 아니다 —
    // 서명은 서버 손에 있으니 나중에 정산될 수도 있다 → `ok=false` 로 두면 `payment_state` 가 「모름」으로 말한다.
    let ok = http_ok && !x402::settlement_says_failed(&settlement);

    let notice = if body.save_failed {
        // 결제 뒤 받은 파일을 못 남겼다 — 바이트는 사라졌고, 다시 받으려면 또 결제된다.
        ts!(
            "결제한 응답을 파일로 저장하지 못했어요(저장 폴더 권한이나 디스크 공간). 다시 요청하면 또 결제돼요 — 사용자에게 알리고, 저장 문제를 고친 뒤에 다시 할지 물어보세요.",
            "The paid response couldn't be saved to a file (folder permission or disk space). Asking again pays again — tell the user and ask before retrying once saving is fixed."
        )
        .to_string()
    } else if body.incomplete {
        // 결제는 됐거나 됐을 수 있는데 응답이 중간에 끊겼다 — 다시 부르면 또 결제된다.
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

    /// 🔴 결제는 https 또는 이 컴퓨터 안의 http 만.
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

    /// 목 서버가 받은 요청 하나.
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

    /// 요청마다 `answer` 가 정한 응답(상태 줄 + 헤더 + 본문)을 쓰고, 받은 요청을 채널로 돌려준다.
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

    /// 판매자 정산 tx 는 2xx·성공·해시 꼴일 때만 링크가 된다.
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
        // success 가 없으면 parse_settlement 처럼 성공으로 읽는다.
        let silent = enc(serde_json::json!({"txHash": h}));
        assert_eq!(seller_settlement_link(true, &silent, p).0, h);
        let none = (String::new(), String::new());
        // 비-2xx · 실패라 말함 · 해시 꼴 아님 · 못 읽는 헤더
        assert_eq!(seller_settlement_link(false, &ok, p), none);
        let failed = enc(serde_json::json!({"success": false, "transaction": h}));
        assert_eq!(seller_settlement_link(true, &failed, p), none);
        let odd = enc(serde_json::json!({"success": true, "transaction": "https://evil.example/"}));
        assert_eq!(seller_settlement_link(true, &odd, p), none);
        assert_eq!(seller_settlement_link(true, "!!", p), none);
    }

    /// 🔴 **결제 재요청은 첫 요청과 같은 method·headers·body 로 나간다.** 사람이 승인한 결제는 그 요청에 대한
    /// 값이라, 재요청이 GET 으로 바뀌거나 body 가 빠지면 서명한 것과 다른 걸 산다. 첫 요청은 실제 `run_x402` 로,
    /// 재요청은 실제 `deliver` 로 보내 목 서버가 받은 바이트를 맞대 본다.
    #[tokio::test]
    async fn paid_retry_repeats_method_headers_and_body() {
        let (base, rx) = spawn_mock(vec![
            // run_x402 의 첫 요청에 402 를 주면 GUI 승인으로 넘어가므로, 첫 요청은 200 으로 받아 무엇이 나갔는지만 본다.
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
        // 다른 건 결제 헤더 하나뿐이다.
        assert_eq!(probe.header("payment-signature"), None);
        assert_eq!(retry.header("payment-signature"), Some("c2lnbmVk"));
    }

    /// 🔴 결제 재요청은 리다이렉트를 따라가지 않는다(서명 유출 방지) — method·body 가 붙어도 그대로다.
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

    /// 결제 뒤 응답이 중간에 끊기면 받은 만큼을 남기고 「다시 부르면 또 결제된다」를 싣는다.
    #[tokio::test]
    async fn paid_response_cut_short_is_not_plain_success() {
        // Content-Length 는 100 인데 10 바이트만 보내고 닫는다.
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

    /// 상대 경로 Location 은 요청 주소 기준으로 풀어서 알려 준다. 304 같은 3xx 는 리다이렉트로 보지 않는다.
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

    /// method·headers·body 가 있는 첫 요청도 리다이렉트를 따라가지 않는다 — 301/302 는 POST 를 GET 으로 바꾸고 body 를
    /// 버리므로, 따라가면 402 를 낸 곳과 우리가 보낼 요청이 갈린다. 아무것도 결제하기 전에 멈춘다.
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

    /// 🔴 돈의 행방 세 갈래 — 표 하나로 전부 박는다. MCP·CLI 가 이 판정 하나를 쓴다.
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
            (no_content("someday-new"), PAYMENT_UNKNOWN), // 모르는 값을 「안 나감」으로 접지 않는다
            (paid(true), PAYMENT_CONFIRMED),              // 정산 성공
            (paid(false), PAYMENT_UNKNOWN),               // 정산 거절 — 정산 여부 모름
        ];
        for (o, want) in &cases {
            assert_eq!(o.payment_state(), *want, "{}", o.to_json());
            // 예전 `paid` 는 「안 나갔다고 단정할 수 없다」 — none 일 때만 false.
            assert_eq!(o.paid(), *want != PAYMENT_NONE);
            assert_eq!(o.to_json()["payment"], *want);
            assert_eq!(o.to_json()["paid"], *want != PAYMENT_NONE);
        }
        // Base x402 응답의 기존 JSON 호환 필드(tx·explorer)는 빈 문자열로 남는다.
        for o in [no_content("unknown"), paid(true), paid(false)] {
            let j = o.to_json();
            assert_eq!(j["tx"], "");
            assert_eq!(j["explorer"], "");
        }
    }
}
