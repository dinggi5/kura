// 승인 결과 폴링, 요청 임대 갱신, 중도 취소 회수 및 타임아웃 경합 처리.
// 대기 종료 시점에 GUI가 이미 전송 중이면 시도 기록을 추적해 이중 결제를 막는다.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::wallet::jigap_dir;

use super::{PaymentRequest, PaymentResult, LATE_SEND_WAIT};

/// `id`가 일치할 때만 요청 파일 삭제를 시도하고 결과를 반환한다(`policy::remove_request_if_mine`).
/// 다른 요청을 원복하기 전에 새 요청이 등록되면 새 파일을 보존하며, 원복하지 못한 요청은 대기 측에서 시간 초과로 처리된다.
pub(super) fn cancel_request_at(path: &Path, id: &str) -> crate::policy::RemoveOutcome {
    crate::policy::remove_request_if_mine(path, id)
}

/// 대기 future가 취소(프로세스 종료 등)되면 내 요청 파일을 회수하는 드롭 가드.
///
/// 대기 측이 사라졌는데 요청이 남으면 응답을 받을 상대 없는 승인 창이 남아 이중 결제를 유발할 수 있다.
/// GUI가 이미 승인을 시작했더라도 `begin_approval`이 동시 진행을 막고,
/// SIGKILL로 Drop이 돌지 못하면 임대 만료·GUI 감시 스레드가 고아 요청을 정리한다.
pub(super) struct CancelOnDrop<'a> {
    pub(super) id: &'a str,
    pub(super) path: &'a Path,
    /// 정상 종료(결과 수신·타임아웃 처리 완료) 시 해제한다.
    pub(super) armed: bool,
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        if self.armed {
            let outcome = cancel_request_at(self.path, self.id);
            if !outcome.confirmed_gone() {
                eprintln!(
                    "[kura] 요청 {}: 중도 종료 시 요청 파일 회수를 확정하지 못했다({outcome:?})",
                    self.id
                );
            }
        }
    }
}

/// 결제 결과를 `timeout`까지 폴링한다. 결과 수신 또는 회수 실패 시 `Some`, 미전송 확정 타임아웃 시 `None`.
///
/// 타임아웃 시 경합 규약(`kura-shared`):
/// 1) 요청 파일을 먼저 회수하고 회수 결과를 확인한다(`RemoveOutcome`),
/// 2) GUI의 시도 기록을 확인해 진행 중(`sending`)이면 `LATE_SEND_WAIT`까지 추가 대기 후
///    완료 결과 또는 `status = "unknown"`을 반환하며,
///    회수를 확정하지 못한 상태(`IoError`)에서는 미전송으로 단정하지 않고 `status = "unknown"`을 반환한다.
///
/// future가 중도 drop되면 `CancelOnDrop`이 요청 파일 회수를 시도한다.
pub async fn await_result(id: &str, timeout: Duration) -> Option<PaymentResult> {
    // 홈 디렉터리를 못 찾으면 요청도 쓰지 못한 상태이므로 빈 경로로 위임한다.
    let dir = jigap_dir().unwrap_or_default();
    await_result_in(&dir, id, timeout, LATE_SEND_WAIT).await
}

/// 지정 디렉터리에서 결과를 폴링하는 내부 구현(테스트 격리용).
pub(super) async fn await_result_in(
    dir: &Path,
    id: &str,
    timeout: Duration,
    late_wait: Duration,
) -> Option<PaymentResult> {
    await_result_with(dir, id, timeout, late_wait, cancel_request_at).await
}

/// 회수 함수를 주입받아 타임아웃·회수 실패 경로를 결정적으로 검증할 수 있는 내부 구현.
pub(super) async fn await_result_with(
    dir: &Path,
    id: &str,
    timeout: Duration,
    late_wait: Duration,
    cancel_fn: impl FnOnce(&Path, &str) -> crate::policy::RemoveOutcome,
) -> Option<PaymentResult> {
    let req_path = dir.join("payment_request.json");
    let res_path = dir.join("payment_result.json");
    let mut guard = CancelOnDrop {
        id,
        path: &req_path,
        armed: true,
    };
    let start = SystemTime::now();
    let mut last_touch = start;
    loop {
        if let Some(r) = take_result(&res_path, id) {
            guard.armed = false;
            return Some(r);
        }
        let elapsed = SystemTime::now().duration_since(start).unwrap_or(timeout);
        if elapsed >= timeout {
            break;
        }
        // 요청 파일의 mtime을 주기적으로 갱신해 임대(`policy::lease_lapsed`)를 유지한다.
        let since_touch = SystemTime::now()
            .duration_since(last_touch)
            .unwrap_or_default();
        if since_touch >= Duration::from_secs(crate::policy::LEASE_TOUCH_SECS) {
            last_touch = SystemTime::now();
            touch_if_mine(&req_path, id);
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    // 1) 요청 파일 회수 시도 및 회수 확정 여부 확인.
    let cancel_outcome = cancel_fn(&req_path, id);
    guard.armed = false;
    // MCP stdout 오염 방지를 위해 로그는 stderr로 출력한다.
    eprintln!(
        "[kura] 요청 {id}: 승인 대기 시간이 다 됐다 — 회수 결과({cancel_outcome:?})와 결제 시도 기록을 본다"
    );
    // 2) 회수 직전 도착한 결과 파일과 시도 기록을 함께 확인한다.
    let late_start = SystemTime::now();
    loop {
        if let Some(r) = take_result(&res_path, id) {
            eprintln!("[kura] 요청 {id}: 거두기 직전에 온 결과 파일로 끝남");
            return Some(r);
        }
        // 시도 기록 읽기·파싱 실패는 미전송으로 단정하지 않고 처리 중으로 취급한다.
        let (rec, verdict) = match crate::policy::read_attempt_at(dir, id) {
            Ok(rec) => {
                let v = crate::policy::after_timeout(rec.as_ref());
                (rec, v)
            }
            Err(_) => (None, crate::policy::AfterTimeout::StillSending),
        };
        match verdict {
            crate::policy::AfterTimeout::NothingSent => {
                if !cancel_outcome.confirmed_gone() {
                    eprintln!(
                        "[kura] 요청 {id}: 요청 파일 회수 미확정({cancel_outcome:?}) — 미전송으로 단정하지 않고 불명 반환"
                    );
                    return Some(PaymentResult::cancel_unconfirmed(id));
                }
                eprintln!("[kura] 요청 {id}: 아무것도 안 나감으로 끝남");
                return None;
            }
            crate::policy::AfterTimeout::Finished => {
                eprintln!("[kura] 요청 {id}: 결제 시도 기록에서 결말을 받음(늦은 전송 갈래)");
                return rec.map(PaymentResult::from_record);
            }
            crate::policy::AfterTimeout::StillSending => {
                let waited = SystemTime::now()
                    .duration_since(late_start)
                    .unwrap_or(late_wait);
                if waited >= late_wait {
                    eprintln!("[kura] 요청 {id}: 늦은 전송을 기다리다 끝남 — 불명");
                    return Some(PaymentResult::still_sending(id, rec));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
}

/// `id`가 일치하는 기존 요청 파일의 mtime만 갱신한다(이미 삭제된 요청을 재생성하지 않음).
pub(super) fn touch_if_mine(path: &Path, id: &str) {
    let mine = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<PaymentRequest>(&s).ok())
        .is_some_and(|r| r.id == id);
    if mine {
        if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
            let _ = f.set_modified(SystemTime::now());
        }
    }
}

/// `id`가 일치하는 결과 파일을 읽고 삭제한다.
fn take_result(path: &Path, id: &str) -> Option<PaymentResult> {
    let r = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<PaymentResult>(&s).ok())
        .filter(|r| r.id == id)?;
    let _ = fs::remove_file(path);
    Some(r)
}
