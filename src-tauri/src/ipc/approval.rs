// 결제 승인 직렬화(single-flight), RAII 진행 가드, 시도 기록 영속화 및 결과 매핑.

use super::{lease_lapsed, read_request, resolve_request, PaymentRequest, PaymentResult};
use crate::finance::{FinanceOp, FinancePermit, FINANCE_GATE};
use crate::i18n::ts;
use crate::store::{jigap_dir, now_secs, write_json};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

/// 현재 진행 중인 승인 수(실제 동시 실행은 `begin_approval` 이 1건으로 제한, RAII Drop 대칭용 카운터).
static APPROVALS_IN_FLIGHT: AtomicU64 = AtomicU64::new(0);

/// 승인 시작, 거부, 감시 스레드의 실패 처리 간 순서 역전(이중 결제)을 막는 직렬화 잠금.
pub(super) static APPROVAL_ARBITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 승인 처리 구간을 표시하는 RAII 가드(조기 반환 시 Drop 이 카운터를 복원).
pub(crate) struct ApprovalGuard;

impl ApprovalGuard {
    /// `begin_approval` 잠금 내부에서만 호출한다.
    pub(super) fn acquire() -> Self {
        APPROVALS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ApprovalGuard {
    fn drop(&mut self) {
        APPROVALS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 승인 처리를 시작하고 RAII 가드를 반환한다.
/// 이미 진행 중인 승인이 있거나, 업데이트 설치 중이거나, 요청이 취소·만료·중복 처리 대상이면 거절한다.
/// 순차 재시도(이전 승인이 끝난 뒤의 새 요청)는 한도·신뢰 주소·중복 결제 감지가 담당한다.
pub(crate) fn begin_approval(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
) -> Result<ApprovalGuard, String> {
    // 업데이트 설치로 곧 재시작하므로 새 승인을 시작하지 않는다.
    if crate::update::is_installing() {
        return Err(ts!(
            "업데이트를 설치하는 중이에요. 앱이 다시 켜진 뒤 승인하세요.",
            "An update is installing. Approve once the app has restarted."
        )
        .into());
    }
    FINANCE_GATE
        .validate_before_commit(permit, permit.op() == FinanceOp::AutoApproval)
        .map_err(|e| e.user_message())?;
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "승인을 시작할 수 없어요. 앱을 다시 시작해 주세요.",
            "Couldn't start the approval. Please restart the app."
        )
    })?;
    // 진행 중인 승인의 시도 기록을 덮어쓰지 않도록 기록 접근 전에 겹침을 먼저 거절한다.
    if approval_in_flight() {
        return Err(in_flight_message());
    }
    // 프로세스 간 잠금이 없으므로 순서 규약(GUI: 시도 기록 쓰기 -> 요청 확인, MCP: 요청 삭제 -> 시도 기록 읽기)을
    // 지켜 전송 시작을 MCP 가 놓치지 않게 한다. 기존 기록을 읽지 못하면 이중 결제 방지를 위해 거부한다.
    let Ok(prev) = read_attempt(&req.id) else {
        return Err(ts!(
            "이 결제의 처리 기록을 읽지 못했어요. 이미 나갔을 수 있어 다시 승인하지 않습니다 — 내역을 확인하세요.",
            "Couldn't read this payment's processing record. It may already have gone out, so it won't be approved again — check the history."
        )
        .into());
    };
    if !crate::policy::attempt_allows_retry(prev.as_ref()) {
        return Err(ts!(
            "이 결제는 이미 처리됐거나, 나갔는지 확인하지 못한 상태예요. 다시 승인하지 않습니다 — 내역을 확인하세요.",
            "This payment was already processed, or its outcome couldn't be confirmed. It won't be approved again — check the history."
        )
        .into());
    }
    let now = now_secs();
    write_attempt(&crate::policy::AttemptRecord {
        v: 1,
        id: req.id.clone(),
        state: crate::policy::ATTEMPT_SENDING.into(),
        kind: req.kind.clone(),
        chain_id: req.chain_id,
        started: now,
        updated: now,
        status: String::new(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: None,
    })?;
    // 임대가 만료되지 않은 요청이 여전히 대기 중인지 파일에서 재확인한다.
    let pending = read_request().filter(|r| !lease_lapsed(r)).map(|r| r.id);
    if let Err(e) = admit_approval(pending.as_deref(), &req.id, false) {
        // 그사이 요청이 취소됐으면 기록한 sending 상태를 원복한다.
        restore_attempt(&req.id, prev.as_ref());
        return Err(e);
    }
    Ok(ApprovalGuard::acquire())
}

/// 동시 승인 거절 문구.
fn in_flight_message() -> String {
    ts!(
        "결제를 아직 처리하는 중이에요. 끝난 뒤 다시 시도하세요. 한참 이대로면 앱을 다시 시작해 주세요.",
        "A payment is still being processed. Try again once it finishes — and if it stays this way, restart the app."
    )
    .into()
}

/// 승인 결과를 시도 기록에 먼저 저장한 뒤 대기 요청의 결과 파일을 쓴다.
/// MCP 가 시간 초과로 요청을 거둔 뒤에도 시도 기록에서 최종 결과를 확인할 수 있어야 한다.
/// - Ok(approved) -> done, Ok(unknown) -> unknown(요청 소비)
/// - Err(NEEDS_PASSWORD) -> handed(사람 승인 전환), 그 외 Err -> failed(요청 유지)
pub(crate) fn finish_approval(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
    outcome: Result<PaymentResult, String>,
) -> Result<PaymentResult, String> {
    let started = read_attempt(&req.id)
        .ok()
        .flatten()
        .map(|r| r.started)
        .unwrap_or_else(now_secs);
    let mut rec = crate::policy::AttemptRecord {
        v: 1,
        id: req.id.clone(),
        state: String::new(),
        kind: req.kind.clone(),
        chain_id: req.chain_id,
        started,
        updated: now_secs(),
        status: String::new(),
        tx_hash: String::new(),
        detail: String::new(),
        x402: None,
    };
    // 시도 기록에도 외부에서 읽을 수 있는 서명이 담긴다.
    let outcome = outcome.and_then(|r| {
        if r.x402.is_some() {
            crate::x402::validate_release(permit, permit.op() == FinanceOp::AutoApproval)?;
        }
        Ok(r)
    });
    match outcome {
        Ok(r) => {
            rec.state = if r.status == "unknown" {
                crate::policy::ATTEMPT_UNKNOWN
            } else {
                crate::policy::ATTEMPT_DONE
            }
            .into();
            rec.status = r.status.clone();
            rec.tx_hash = r.tx_hash.clone();
            rec.detail = r.detail.clone();
            rec.x402 = r.x402.as_ref().and_then(|p| serde_json::to_value(p).ok());
            let _ = write_attempt(&rec);
            // 결제는 완료됐으므로 결과 파일 쓰기 실패로 전체를 실패 반환하지 않는다(MCP 는 시도 기록에서 확인).
            if let Err(e) = resolve_request(&r) {
                eprintln!("[ipc] 결과 파일을 못 씀: {e}");
            }
            Ok(r)
        }
        // 자율 승인이 비밀번호 입력으로 넘어간 경우는 실패가 아닌 handed 로 기록한다.
        Err(e) if e == crate::session::NEEDS_PASSWORD => {
            rec.state = crate::policy::ATTEMPT_HANDED.into();
            let _ = write_attempt(&rec);
            Err(e)
        }
        Err(e) => {
            rec.state = crate::policy::ATTEMPT_FAILED.into();
            rec.status = "failed".into();
            rec.detail = e.clone();
            let _ = write_attempt(&rec);
            Err(e)
        }
    }
}

/// 송금 결과를 승인 결과로 변환한다. 불명(`SendError::Unknown`)은 요청을 소비하도록 `Ok(unknown)` 으로 매핑한다.
pub(crate) fn result_from_send(
    id: &str,
    sent: Result<String, crate::transfer::SendError>,
) -> Result<PaymentResult, String> {
    use crate::transfer::SendError;
    match sent {
        Ok(hash) => Ok(PaymentResult {
            id: id.to_string(),
            status: "approved".into(),
            tx_hash: hash,
            detail: String::new(),
            x402: None,
        }),
        Err(SendError::Unknown { hash, msg }) => Ok(PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: hash,
            detail: msg,
            x402: None,
        }),
        Err(SendError::Failed(m)) => Err(m),
    }
}

/// 거부·감시 실패 처리 전 이미 끝난 결제(done·unknown)가 있는지 시도 기록을 확인한다.
/// 결말이 있으면 그 결과를 반환해 재전달하고, 전송 중이거나 기록 읽기 실패 시 `Err(())` 로 덮어쓰기를 막는다.
pub(super) fn settled_attempt_result(id: &str) -> Result<Option<PaymentResult>, ()> {
    let Some(rec) = read_attempt(id)? else {
        return Ok(None);
    };
    if crate::policy::attempt_allows_retry(Some(&rec)) {
        return Ok(None);
    }
    if rec.state != crate::policy::ATTEMPT_DONE && rec.state != crate::policy::ATTEMPT_UNKNOWN {
        return Err(());
    }
    Ok(Some(PaymentResult {
        id: rec.id,
        status: rec.status,
        tx_hash: rec.tx_hash,
        detail: rec.detail,
        x402: rec.x402.and_then(|v| serde_json::from_value(v).ok()),
    }))
}

/// WebView 무응답 시 감시 스레드가 대기 요청에 기록할 결과를 판정한다.
/// 반환의 bool 은 사용자 OS 알림 여부(미착수 요청의 실패만 true).
pub(super) fn dead_window_result(id: String) -> Option<(PaymentResult, bool)> {
    match settled_attempt_result(&id) {
        Ok(Some(r)) => Some((r, false)),
        Err(()) => None,
        Ok(None) => Some((
            PaymentResult {
                id,
                status: "failed".into(),
                tx_hash: String::new(),
                detail: ts!(
                    "지갑 앱 화면이 응답하지 않아 승인 창을 띄우지 못했어요. 앱을 다시 시작한 뒤 다시 요청하세요.",
                    "The wallet app's window isn't responding, so the approval prompt couldn't be shown. Restart the app and try again."
                )
                .into(),
                x402: None,
            },
            true,
        )),
    }
}

/// 거부·감시 실패 등 미착수 종결 결과를 시도 기록(`done`)으로 먼저 영속화한다.
/// 결과 전달 뒤 요청 파일 회수에 실패하더라도 해당 요청 ID 의 재승인을 차단한다.
pub(super) fn record_terminal_attempt(
    req: &PaymentRequest,
    res: &PaymentResult,
) -> Result<(), String> {
    record_terminal_attempt_in(&jigap_dir()?, req, res)
}

pub(super) fn record_terminal_attempt_in(
    dir: &std::path::Path,
    req: &PaymentRequest,
    res: &PaymentResult,
) -> Result<(), String> {
    let now = now_secs();
    let started = crate::policy::read_attempt_at(dir, &req.id)
        .ok()
        .flatten()
        .map(|r| r.started)
        .unwrap_or(now);
    let path = crate::policy::attempt_path(dir, &req.id).ok_or(ts!(
        "결제 요청 번호가 올바르지 않아요.",
        "That payment request id isn't valid."
    ))?;
    write_json(
        path,
        &crate::policy::AttemptRecord {
            v: 1,
            id: req.id.clone(),
            state: crate::policy::ATTEMPT_DONE.into(),
            kind: req.kind.clone(),
            chain_id: req.chain_id,
            started,
            updated: now,
            status: res.status.clone(),
            tx_hash: res.tx_hash.clone(),
            detail: res.detail.clone(),
            x402: res.x402.as_ref().and_then(|p| serde_json::to_value(p).ok()),
        },
    )
}

/// 결제 시도 기록을 읽는다(없으면 Ok(None), 읽기·파싱 실패 시 Err).
fn read_attempt(id: &str) -> Result<Option<crate::policy::AttemptRecord>, ()> {
    crate::policy::read_attempt_at(&jigap_dir().map_err(|_| ())?, id).map_err(|_| ())
}

pub(super) fn write_attempt(rec: &crate::policy::AttemptRecord) -> Result<(), String> {
    let path = crate::policy::attempt_path(&jigap_dir()?, &rec.id).ok_or(ts!(
        "결제 요청 번호가 올바르지 않아요.",
        "That payment request id isn't valid."
    ))?;
    write_json(path, rec)
}

/// 승인 진입 실패 시 직전 시도 기록으로 복원하거나 삭제한다.
fn restore_attempt(id: &str, prev: Option<&crate::policy::AttemptRecord>) {
    match prev {
        Some(r) => {
            let _ = write_attempt(r);
        }
        None => {
            if let Some(p) = jigap_dir()
                .ok()
                .and_then(|d| crate::policy::attempt_path(&d, id))
            {
                let _ = fs::remove_file(p);
            }
        }
    }
}

/// 보존 기간을 넘긴 오래된 결제 시도 기록을 정리한다(감시 스레드가 1시간마다 호출).
pub(super) fn prune_attempts() {
    let Some(dir) = jigap_dir()
        .ok()
        .map(|d| d.join(crate::policy::APPROVALS_DIR))
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for e in entries.flatten() {
        let age = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs());
        if age.is_some_and(crate::policy::attempt_prunable) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// `begin_approval` 의 진입 가능 여부 판정(`APPROVAL_ARBITER` 잠금 안에서 호출).
pub(super) fn admit_approval(
    pending_id: Option<&str>,
    id: &str,
    in_flight: bool,
) -> Result<(), String> {
    if pending_id != Some(id) {
        return Err(ts!(
            "결제 요청이 이미 취소됐거나 시간이 지났어요.",
            "That payment request was already cancelled or timed out."
        )
        .into());
    }
    if in_flight {
        return Err(in_flight_message());
    }
    Ok(())
}

pub(crate) fn approval_in_flight() -> bool {
    APPROVALS_IN_FLIGHT.load(Ordering::SeqCst) > 0
}
