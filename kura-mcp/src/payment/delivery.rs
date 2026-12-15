use super::PaymentResult;
use crate::policy::{self, approval::read_attempt_at, AttemptRead, AttemptStatus};
use std::fs;
use std::path::Path;

#[expect(
    clippy::large_enum_variant,
    reason = "폴링 결과는 한 건만 즉시 소비한다"
)]
pub(super) enum Delivery {
    Ready(PaymentResult),
    Pending,
    Indeterminate,
}

pub(super) fn poll_delivery(dir: &Path, id: &str) -> Delivery {
    use Delivery::*;
    let Some(path) = policy::result_file_path(dir, id) else {
        return Indeterminate;
    };
    match read_attempt_at(dir, id) {
        AttemptRead::Broken => return Indeterminate,
        AttemptRead::Missing => {}
        AttemptRead::Found(rec) => match policy::attempt_status_for_wait(&rec) {
            AttemptStatus::Sending | AttemptStatus::RetryableFailure | AttemptStatus::Handed => {}
            AttemptStatus::Unknown if rec.state != policy::ATTEMPT_UNKNOWN => return Indeterminate,
            _ => {
                if rec
                    .x402
                    .as_ref()
                    .is_some_and(|v| !v.is_object() || !v["authorization"].is_object())
                {
                    return Indeterminate;
                }
                let Ok(x402) = rec.x402.map(serde_json::from_value).transpose() else {
                    return Indeterminate;
                };
                if rec.kind == policy::KIND_X402 && rec.status == "approved" && x402.is_none() {
                    return Indeterminate;
                }
                return Ready(PaymentResult {
                    id: rec.id,
                    status: rec.status,
                    tx_hash: rec.tx_hash,
                    detail: rec.detail,
                    x402,
                });
            }
        },
    }
    match read_result(&path, id, false) {
        Ready(res) => {
            let _ = fs::remove_file(path);
            Ready(res)
        }
        Pending => read_result(&dir.join("payment_result.json"), id, true),
        Indeterminate => Indeterminate,
    }
}

fn read_result(path: &Path, id: &str, shared: bool) -> Delivery {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Delivery::Pending,
        Err(_) => return Delivery::Indeterminate,
    };
    // 공용 파일은 다른 요청의 결과일 수 있어 읽기만 한다.
    let Ok(res) = serde_json::from_slice::<PaymentResult>(&raw) else {
        if shared
            && serde_json::from_slice::<serde_json::Value>(&raw)
                .is_ok_and(|v| v["id"].as_str().is_some_and(|other| other != id))
        {
            return Delivery::Pending;
        }
        return Delivery::Indeterminate;
    };
    if shared && res.id != id {
        return Delivery::Pending;
    }
    if res.id != id
        || !matches!(
            res.status.as_str(),
            "approved" | "rejected" | "failed" | "unknown"
        )
    {
        return Delivery::Indeterminate;
    }
    Delivery::Ready(res)
}
