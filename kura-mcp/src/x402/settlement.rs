use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::Value;

/// 판매자가 보낸 증빙만 판정하며 온체인 정산 여부는 확인하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettlementEvidence {
    Verified { tx: String },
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
            Self::Unverified | Self::HttpRejected => None,
        }
    }
}

pub fn classify_settlement(http_ok: bool, raw_header: &str) -> SettlementEvidence {
    use SettlementEvidence::*;

    if !http_ok {
        return HttpRejected;
    }
    let Ok(bytes) = B64.decode(raw_header.trim()) else {
        return Unverified;
    };
    let Ok(receipt) = serde_json::from_slice::<Value>(&bytes) else {
        return Unverified;
    };
    let tx = ["transaction", "txHash"]
        .into_iter()
        .filter_map(|key| receipt.get(key)?.as_str())
        .find(|s| is_tx_hash(s));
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
