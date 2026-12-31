// x402 실행 결과 타입(`X402Outcome`·`X402Result`)과 MCP·CLI 공통 JSON 직렬화.

use crate::erc8004::AgentTrust;
use crate::fetch::FetchedBody;
use crate::i18n::{lang, Lang};
use crate::x402::SettlementEvidence;

/// x402 리소스 요청 결과.
// 호출당 1회 생성되어 즉시 직렬화되므로 배리언트 크기 차이를 허용한다.
#[allow(clippy::large_enum_variant)]
pub enum X402Outcome {
    /// 402 응답이 아니어 결제 없이 본문을 수신함.
    NotPaid { http_status: u16, body: FetchedBody },
    /// 결제가 필요했으나 승인되지 않음(`rejected` | `failed`).
    Declined { status: String, detail: String },
    /// 견적이 가격 상한을 넘어 서명을 요청하지 않음(미결제 확정).
    SkippedPrice {
        required_usdc: String,
        max_usdc: String,
        pay_to: String,
        resource: String,
    },
    /// 서명된 인가를 전송했으나 응답을 받지 못함(정산 여부 불명, 자동 재결제 방지용).
    PaidNoContent {
        /// 상태 사유(`"unknown"`).
        reason: String,
        notice: String,
    },
    /// 결제 헤더를 전송하고 서버 응답을 수신함.
    Paid {
        /// 저장 실패·응답 잘림 안내에 정산 경고는 출력 언어에 맞춰 덧붙인다.
        notice: String,
        http_status: u16,
        evidence: SettlementEvidence,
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
    /// 앞서 결제한 응답을 판매자가 허락한 기간 안에 다시 돌려줌(이번에는 결제하지 않음).
    Cached {
        /// 처음 결제했던 USDC 금액(이번에 아낀 금액).
        saved: String,
        pay_to: String,
        resource: String,
        http_status: u16,
        cached_at: u64,
        expires_at: u64,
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
            X402Outcome::NotPaid { .. }
            | X402Outcome::Declined { .. }
            | X402Outcome::SkippedPrice { .. }
            | X402Outcome::Cached { .. } => PAYMENT_NONE,
            X402Outcome::Paid {
                evidence: SettlementEvidence::Verified { .. },
                ..
            } => PAYMENT_CONFIRMED,
            X402Outcome::PaidNoContent { .. } | X402Outcome::Paid { .. } => PAYMENT_UNKNOWN,
        }
    }

    /// 응답이 일부만 남았거나 저장에 실패한 경우에도 재결제 경고를 함께 표시한다.
    pub fn notice(&self, lang: Lang) -> String {
        match self {
            Self::Paid {
                evidence, notice, ..
            } => {
                use SettlementEvidence::*;
                let warning = match (evidence, lang) {
                    (Unverified, Lang::Ko) => "응답을 받았지만 정산 증빙을 확인하지 못했습니다. 다시 결제하지 말고 지갑 내역을 확인하십시오.",
                    (Unverified, Lang::En) => "Response received, but settlement could not be verified. Do not pay again. Check wallet history.",
                    (Pending { .. }, Lang::Ko) => "판매자가 정산 대기 중이라고 알려 왔습니다. 아직 온체인 정산을 확인하지 못했습니다. 자동으로 재시도하지 마십시오. 다시 결제하지 말고 지갑 내역을 확인하십시오.",
                    (Pending { .. }, Lang::En) => "The seller reported that settlement is pending. Kura has not yet confirmed settlement on-chain. Never retry automatically. Do not pay again. Check wallet history.",
                    _ => return notice.clone(),
                };
                if notice.is_empty() {
                    warning.into()
                } else {
                    format!("{notice}\n{warning}")
                }
            }
            Self::PaidNoContent { notice, .. } => notice.clone(),
            _ => String::new(),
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
            X402Outcome::SkippedPrice {
                required_usdc,
                max_usdc,
                pay_to,
                resource,
            } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": "skipped_price",
                "required_usdc": required_usdc,
                "max_usdc": max_usdc,
                "asset": "USDC",
                "pay_to": pay_to,
                "resource": resource,
            }),
            // 기존 JSON 소비자 호환을 위해 `tx`·`explorer`는 빈 문자열을 유지한다.
            X402Outcome::PaidNoContent { reason, notice } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": reason,   // unknown
                "tx": "", "explorer": "",
                "notice": notice,
            }),
            X402Outcome::Paid {
                http_status,
                evidence,
                amount,
                pay_to,
                resource,
                settlement,
                settlement_tx,
                settlement_explorer,
                body,
                ..
            } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": match evidence {
                    SettlementEvidence::Verified { .. } => "ok",
                    SettlementEvidence::Unverified => "settlement_unverified",
                    SettlementEvidence::Pending { .. } => "settlement_pending",
                    SettlementEvidence::Failed { .. } | SettlementEvidence::HttpRejected => "settlement_failed",
                },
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
                "notice": self.notice(lang()),
                "body": body.text,
            }),
            X402Outcome::Cached {
                saved,
                pay_to,
                resource,
                http_status,
                cached_at,
                expires_at,
                body,
            } => serde_json::json!({
                "paid": paid, "payment": payment,
                "status": "cached", "cached": true,
                "http_status": http_status,
                "saved": saved,
                "asset": "USDC",
                "pay_to": pay_to,
                "resource": resource,
                "cached_at": cached_at,
                "expires_at": expires_at,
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

    /// MCP·CLI 공통 JSON 표현에 서명된 영수증 본문 해시(`receipt_sha256`)를 함께 싣는다(1회 소비).
    pub fn to_json_with_receipt(&self) -> serde_json::Value {
        let mut v = self.to_json();
        if let Self::Paid { settlement_tx, .. } = self {
            if let Some(sha) = (!settlement_tx.is_empty())
                .then(|| crate::payment::take_receipt_sha256(settlement_tx))
                .flatten()
            {
                v["receipt_sha256"] = serde_json::json!(sha);
            }
        }
        v
    }

    /// 본문이 포함된 결과에서 `FetchedBody`를 반환한다.
    pub fn body(&self) -> Option<&FetchedBody> {
        match self {
            X402Outcome::NotPaid { body, .. }
            | X402Outcome::Paid { body, .. }
            | X402Outcome::Cached { body, .. } => Some(body),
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

pub(super) fn withheld_notice() -> String {
    crate::ts!(
        "출처를 기록하지 못해 응답을 숨겼습니다. 이미 서명을 보냈으니 다시 결제하지 말고 지갑 내역을 확인하십시오.",
        "The response was withheld because source tracking failed. The signature was sent. Do not pay again. Check wallet history."
    ).into()
}
