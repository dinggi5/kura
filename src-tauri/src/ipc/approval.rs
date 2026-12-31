// 결제 승인 직렬화(single-flight), RAII 진행 가드, 시도 기록 영속화 및 결과 매핑.

use super::delivery::{persist_executed, resolve_request, write_attempt};
use super::{acquire_slot, live_locked, PaymentRequest, PaymentResult};
use crate::finance::{FinanceOp, FinancePermit, FINANCE_GATE};
use crate::i18n::ts;
use crate::store::{data_dir, now_secs};
use std::sync::atomic::{AtomicU64, Ordering};

/// 현재 진행 중인 승인 수(실제 동시 실행은 `begin_approval` 이 1건으로 제한, RAII Drop 대칭용 카운터).
static APPROVALS_IN_FLIGHT: AtomicU64 = AtomicU64::new(0);

/// 교착을 피하려면 FinancePermit → APPROVAL_ARBITER → PaymentSlot 순서로 잠근다.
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
    begin_approval_with(permit, req, write_attempt)
}

pub(super) fn begin_approval_with(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
    write_sending: impl FnOnce(&crate::policy::AttemptRecord) -> Result<(), String>,
) -> Result<ApprovalGuard, String> {
    // 업데이트 설치로 곧 재시작하므로 새 승인을 시작하지 않는다.
    if crate::update::is_installing() {
        return Err(ts!(
            "업데이트를 설치하는 중입니다. 앱이 다시 켜진 뒤 승인하십시오.",
            "An update is installing. Approve once the app has restarted."
        )
        .into());
    }
    FINANCE_GATE
        .validate_before_commit(permit, permit.op() == FinanceOp::AutoApproval)
        .map_err(|e| e.user_message())?;
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| {
        ts!(
            "승인을 시작할 수 없습니다. 앱을 다시 시작해 주십시오.",
            "Couldn't start the approval. Please restart the app."
        )
    })?;
    // 진행 중인 승인의 시도 기록을 덮어쓰지 않도록 기록 접근 전에 겹침을 먼저 거절한다.
    if approval_in_flight() {
        return Err(in_flight_message());
    }
    // 요청 확인과 sending 기록 사이에 MCP가 취소하지 못하도록 한다.
    let slot = acquire_slot()?;
    let verify = || admit_approval(live_locked(&slot).as_ref(), req, approval_in_flight());
    verify()?;
    let Ok(prev) = read_attempt(&req.id) else {
        return Err(ts!(
            "이 결제의 처리 기록을 읽지 못했습니다. 이미 나갔을 수 있어 다시 승인하지 않습니다 — 내역을 확인하십시오.",
            "Couldn't read this payment's processing record. It may already have gone out, so it won't be approved again — check the history."
        )
        .into());
    };
    if !crate::policy::attempt_allows_retry(prev.as_ref()) {
        return Err(ts!(
            "이 결제는 이미 처리됐거나, 나갔는지 확인하지 못한 상태입니다. 다시 승인하지 않습니다 — 내역을 확인하십시오.",
            "This payment was already processed, or its outcome couldn't be confirmed. It won't be approved again — check the history."
        )
        .into());
    }
    let now = now_secs();
    write_sending(&crate::policy::AttemptRecord {
        v: crate::policy::ATTEMPT_VERSION,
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
    // 구버전 MCP는 잠금 없이 기록 도중에도 요청을 회수할 수 있다.
    if let Err(error) = verify() {
        super::delivery::restore_attempt(&req.id, prev.as_ref())?;
        return Err(error);
    }
    Ok(ApprovalGuard::acquire())
}

/// 동시 승인 거절 문구.
fn in_flight_message() -> String {
    ts!(
        "결제를 아직 처리하는 중입니다. 끝난 뒤 다시 시도하십시오. 한참 이대로면 앱을 다시 시작해 주십시오.",
        "A payment is still being processed. Try again once it finishes — and if it stays this way, restart the app."
    )
    .into()
}

/// 잠시 뒤 다시 시도하면 풀리는 승인 시작 거절(요청 교체·다른 승인 진행·슬롯 경합).
pub(crate) fn begin_is_transient(e: &str) -> bool {
    e == "REVIEW_CHANGED"
        || e == in_flight_message()
        || e == crate::policy::SlotError::Busy.to_string()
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
    match outcome {
        Ok(r) => {
            if r.x402.is_some() {
                // 세션이 만료되면 서명은 공개하지 않고 승인 시도만 종결한다.
                if let Err(e) = release_authorization(permit, req, &r) {
                    deliver_executed(
                        req,
                        &PaymentResult {
                            id: req.id.clone(),
                            status: "failed".into(),
                            tx_hash: String::new(),
                            detail: "AUTHORIZATION_NOT_RELEASED".into(),
                            x402: None,
                        },
                    );
                    return Err(e);
                }
            } else {
                deliver_executed(req, &r);
            }
            Ok(r)
        }
        Err(e) => {
            let handed = e == crate::session::NEEDS_PASSWORD;
            let rec = crate::policy::AttemptRecord {
                v: crate::policy::ATTEMPT_VERSION,
                id: req.id.clone(),
                state: if handed {
                    crate::policy::ATTEMPT_HANDED
                } else {
                    crate::policy::ATTEMPT_FAILED
                }
                .into(),
                kind: req.kind.clone(),
                chain_id: req.chain_id,
                started: read_attempt(&req.id)
                    .ok()
                    .flatten()
                    .map_or_else(now_secs, |r| r.started),
                updated: now_secs(),
                status: if handed {
                    String::new()
                } else {
                    "failed".into()
                },
                tx_hash: String::new(),
                detail: if handed {
                    String::new()
                } else {
                    "APPROVAL_FAILED".into()
                },
                x402: None,
            };
            write_attempt(&rec)?;
            Err(e)
        }
    }
}

fn deliver_executed(req: &PaymentRequest, res: &PaymentResult) {
    persist_executed(req, res);
    let Ok(_lock) = APPROVAL_ARBITER.lock() else {
        return;
    };
    if let Err(e) = resolve_request(req, res) {
        eprintln!("[ipc] 결제 결과 전달 실패: {e}");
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
        Err(SendError::Unknown { hash, .. }) => Ok(PaymentResult {
            id: id.to_string(),
            status: "unknown".into(),
            tx_hash: hash,
            detail: "SUBMISSION_UNKNOWN".into(),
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
        x402: rec
            .x402
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| ())?,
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
                    "지갑 앱 화면이 응답하지 않아 승인 창을 띄우지 못했습니다. 앱을 다시 시작한 뒤 다시 요청하십시오.",
                    "The wallet app's window isn't responding, so the approval prompt couldn't be shown. Restart the app and try again."
                )
                .into(),
                x402: None,
            },
            true,
        )),
    }
}

/// 결제 시도 기록을 읽는다(없으면 Ok(None), 읽기·파싱 실패 시 Err).
fn read_attempt(id: &str) -> Result<Option<crate::policy::AttemptRecord>, ()> {
    crate::policy::read_attempt_at(&data_dir().map_err(|_| ())?, id).map_err(|_| ())
}

/// `begin_approval` 의 진입 가능 여부 판정(`APPROVAL_ARBITER` 잠금 안에서 호출).
pub(super) fn admit_approval(
    pending: Option<&PaymentRequest>,
    req: &PaymentRequest,
    in_flight: bool,
) -> Result<(), String> {
    if !pending.is_some_and(|live| {
        super::review::same_pending(req, live) && super::secs_left(live, now_secs()) > 0
    }) {
        return Err("REVIEW_CHANGED".into());
    }
    if in_flight {
        return Err(in_flight_message());
    }
    Ok(())
}

// 서명을 담은 시도 기록도 MCP가 읽을 수 있다. 슬롯을 획득한 뒤 원문을 다시 대조하고
// 결과 기록·회수까지 같은 슬롯을 보유한다. 봉인 잠금은 슬롯 진입 전에 해제한다.
fn release_authorization(
    permit: &FinancePermit<'_>,
    req: &PaymentRequest,
    result: &PaymentResult,
) -> Result<(), String> {
    let auto = permit.op() == FinanceOp::AutoApproval;
    super::ensure_current(req)?;
    crate::x402::validate_release(permit, auto)?;
    let _lock = APPROVAL_ARBITER.lock().map_err(|_| in_flight_message())?;
    let slot = acquire_slot()?;
    admit_approval(live_locked(&slot).as_ref(), req, false)?;
    let _release = crate::session::release_guard();
    FINANCE_GATE
        .validate_before_commit(permit, auto)
        .map_err(|e| e.user_message())?;
    persist_executed(req, result);
    if let Err(e) = super::delivery::release_slot(&slot, req, result) {
        eprintln!("[ipc] 결제 결과 전달 실패: {e}");
    }
    Ok(())
}

pub(crate) fn approval_in_flight() -> bool {
    APPROVALS_IN_FLIGHT.load(Ordering::SeqCst) > 0
}
