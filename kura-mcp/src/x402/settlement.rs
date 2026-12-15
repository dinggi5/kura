use super::X402Authorization;
use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::Value;

pub struct SettlementExpect<'a> {
    pub protocol_version: u8,
    pub chain_id: u64,
    pub payer: &'a str,
    pub amount: &'a str,
}

impl<'a> SettlementExpect<'a> {
    pub fn new(protocol_version: u8, chain_id: u64, auth: &'a X402Authorization) -> Self {
        Self {
            protocol_version,
            chain_id,
            payer: &auth.from,
            amount: &auth.value,
        }
    }

    fn matches(&self, receipt: &Value) -> bool {
        let network_ok = match receipt.get("network") {
            None => self.protocol_version == 1,
            Some(Value::String(network)) => [BASE_MAINNET, BASE_SEPOLIA].iter().any(|chain| {
                chain.chain_id == self.chain_id
                    && (network == chain.x402_network_caip2 || network == chain.x402_network_v1)
            }),
            Some(_) => false,
        };
        network_ok
            && receipt.get("payer").is_none_or(|payer| {
                payer
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(self.payer))
            })
            && receipt
                .get("amount")
                .is_none_or(|amount| amount.as_str() == Some(self.amount))
    }
}

/// 판매자가 보낸 증빙만 판정하며 온체인 정산 여부는 확인하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettlementEvidence {
    Verified { tx: String },
    Pending { tx: String },
    Failed { tx: String },
    Unverified,
    HttpRejected,
}

impl SettlementEvidence {
    /// 명시적인 성공·실패 보고만 지갑 내역에 반영한다.
    pub fn record(&self) -> Option<(&str, bool)> {
        match self {
            Self::Verified { tx } => Some((tx, true)),
            Self::Failed { tx } => Some((tx, false)),
            Self::Pending { .. } | Self::Unverified | Self::HttpRejected => None,
        }
    }
}

pub fn classify_settlement(
    http_ok: bool,
    raw_header: &str,
    expect: &SettlementExpect<'_>,
) -> SettlementEvidence {
    use SettlementEvidence::*;

    let receipt = B64
        .decode(raw_header.trim())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    let matches = expect.matches(&receipt);
    let tx = ["transaction", "txHash"]
        .into_iter()
        .filter_map(|key| receipt.get(key)?.as_str())
        .find(|s| is_tx_hash(s));

    // HTTP 오류여도 정산이 진행 중일 수 있다. 다른 결제의 해시는 노출하지 않는다.
    if receipt["errorReason"] == "settlement_pending" {
        return Pending {
            tx: tx.filter(|_| matches).unwrap_or_default().into(),
        };
    }
    if !http_ok {
        return HttpRejected;
    }
    if !matches {
        return Unverified;
    }
    match (receipt.get("success").and_then(Value::as_bool), tx) {
        (Some(true), Some(tx)) => Verified { tx: tx.into() },
        (Some(false), tx) => Failed {
            tx: tx.unwrap_or_default().into(),
        },
        _ => Unverified,
    }
}

pub fn is_tx_hash(s: &str) -> bool {
    s.len() == 66 && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}
