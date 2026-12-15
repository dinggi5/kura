// x402 실행 결과 타입(`X402Outcome`·`X402Result`)과 MCP·CLI 공통 JSON 직렬화.

use crate::erc8004::AgentTrust;
use crate::fetch::FetchedBody;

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
