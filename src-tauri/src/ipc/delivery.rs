use super::{acquire_slot, PaymentRequest, PaymentResult};
use crate::i18n::ts;
use crate::policy::{self, AttemptRecord, PaymentSlot};
use crate::store::{jigap_dir, now_secs, write_atomic_durable, write_json, DurableError};
use std::fs;
use std::path::{Path, PathBuf};

fn durable(path: Option<PathBuf>, record: &impl serde::Serialize) -> Result<(), String> {
    let path = path.ok_or(ts!(
        "결제 요청 번호가 올바르지 않습니다.",
        "That payment request id isn't valid."
    ))?;
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    write_atomic_durable(&path, &bytes).map_err(|e| match e {
        DurableError::NotWritten(s) | DurableError::NotDurable(s) => s,
    })
}

pub(super) fn write_attempt(rec: &AttemptRecord) -> Result<(), String> {
    durable(policy::attempt_path(&jigap_dir()?, &rec.id), rec)
}

pub(super) fn restore_attempt(id: &str, previous: Option<&AttemptRecord>) -> Result<(), String> {
    if let Some(record) = previous {
        return write_attempt(record);
    }
    let dir = jigap_dir()?;
    let path = policy::attempt_path(&dir, id).ok_or(ts!(
        "결제 요청 번호가 올바르지 않습니다.",
        "That payment request id isn't valid."
    ))?;
    fs::remove_file(path)
        .and_then(|()| fs::File::open(dir.join(policy::APPROVALS_DIR))?.sync_all())
        .map_err(|e| e.to_string())
}

pub(super) fn record_terminal_attempt(
    req: &PaymentRequest,
    res: &PaymentResult,
) -> Result<(), String> {
    record_terminal_attempt_in(&jigap_dir()?, req, res)
}

pub(super) fn record_terminal_attempt_in(
    dir: &Path,
    req: &PaymentRequest,
    res: &PaymentResult,
) -> Result<(), String> {
    let now = now_secs();
    let started = policy::read_attempt_at(dir, &req.id)
        .ok()
        .flatten()
        .map_or(now, |r| r.started);
    let rec = AttemptRecord {
        v: policy::ATTEMPT_VERSION,
        id: req.id.clone(),
        state: if res.status == "unknown" {
            policy::ATTEMPT_UNKNOWN
        } else {
            policy::ATTEMPT_DONE
        }
        .into(),
        kind: req.kind.clone(),
        chain_id: req.chain_id,
        started,
        updated: now,
        status: res.status.clone(),
        tx_hash: res.tx_hash.clone(),
        detail: res.detail.clone(),
        x402: res
            .x402
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| e.to_string())?,
    };
    durable(policy::attempt_path(dir, &rec.id), &rec)
}

pub(super) fn persist_executed(req: &PaymentRequest, res: &PaymentResult) {
    if let Err(e) = record_terminal_attempt(req, res) {
        eprintln!("[ipc] 결제 시도 기록 저장 실패: {e}");
        // 두 경로가 모두 실패해도 sending을 유지해 중복 승인을 막는다.
        let fallback =
            jigap_dir().and_then(|dir| durable(policy::result_file_path(&dir, &req.id), res));
        if let Err(e) = fallback {
            eprintln!("[ipc] 결제 결과 별도 저장 실패: {e}");
        }
    }
}

pub(super) fn resolve_request(req: &PaymentRequest, res: &PaymentResult) -> Result<(), String> {
    let slot = acquire_slot()?;
    release_slot(&slot, req, res)
}

pub(super) fn release_slot(
    slot: &PaymentSlot,
    req: &PaymentRequest,
    res: &PaymentResult,
) -> Result<(), String> {
    if req.id != res.id
        || !super::read_locked(slot).is_some_and(|live| super::review::same_pending(req, &live))
    {
        return Ok(());
    }
    // 구버전은 공용 파일만 읽으므로 다음 요청을 받기 전에 결과를 쓴다.
    let legacy = if req.result_protocol == 0 {
        write_json(jigap_dir()?.join("payment_result.json"), res)
    } else {
        Ok(())
    };
    if !slot.remove_if_mine(&req.id).confirmed_gone() {
        return Err(ts!(
            "결제 요청을 회수하지 못했습니다.",
            "Couldn't remove the payment request."
        )
        .into());
    }
    legacy
}

pub(super) fn prune_attempts() {
    let Ok(dir) = jigap_dir() else { return };
    for sub in [policy::APPROVALS_DIR, "results"] {
        let Ok(entries) = fs::read_dir(dir.join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| s.strip_suffix(".json"))
            else {
                continue;
            };
            if !policy::attempt_id_ok(id) || !expired(&path) {
                continue;
            }
            let Ok(_lock) = super::approval::APPROVAL_ARBITER.lock() else {
                return;
            };
            let Ok(slot) = acquire_slot() else { return };
            if slot
                .pending_id()
                .is_ok_and(|active| active.as_deref() != Some(id))
                && expired(&path)
            {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn expired(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| policy::attempt_prunable(age.as_secs()))
}
