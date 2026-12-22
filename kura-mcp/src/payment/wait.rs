// 승인 결과 폴링, 요청 임대 갱신, 중도 취소 회수 및 타임아웃 경합 처리.
// 대기 종료 시점에 GUI가 이미 전송 중이면 시도 기록을 추적해 이중 결제를 막는다.

use super::delivery::{poll_delivery, Delivery};
use crate::policy::{self, PaymentSlot, RemoveOutcome};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::wallet::data_dir;

use super::{PaymentResult, LATE_SEND_WAIT};

fn acquire_slot(path: &Path) -> Option<PaymentSlot> {
    let slot = PaymentSlot::acquire_timeout(path.parent()?, Duration::from_millis(500)).ok()?;
    (slot.request_path() == path).then_some(slot)
}

pub(super) fn cancel_request_at(path: &Path, id: &str) -> RemoveOutcome {
    acquire_slot(path).map_or(RemoveOutcome::IoError, |slot| slot.remove_if_mine(id))
}

pub(super) fn touch_if_mine(path: &Path, id: &str) {
    if let Some(slot) = acquire_slot(path) {
        let _ = slot.touch_if_mine(id);
    }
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
/// 지정 데이터 폴더에서 결제 결과를 `timeout`까지 폴링하고 영수증 서명자 핸드오프를 묶는다.
pub async fn await_result_at(dir: &Path, id: &str, timeout: Duration) -> Option<PaymentResult> {
    let result = await_result_in(dir, id, timeout, LATE_SEND_WAIT).await;
    super::handoff::bind(id, result.as_ref());
    result
}

pub async fn await_result(id: &str, timeout: Duration) -> Option<PaymentResult> {
    // 홈 디렉터리를 못 찾으면 요청도 쓰지 못한 상태이므로 빈 경로로 위임한다.
    let dir = data_dir().unwrap_or_default();
    await_result_at(&dir, id, timeout).await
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
    let mut guard = CancelOnDrop {
        id,
        path: &req_path,
        armed: true,
    };
    let start = SystemTime::now();
    let mut last_touch = start;
    let mut indeterminate = false;
    loop {
        match poll_delivery(dir, id) {
            Delivery::Indeterminate => indeterminate = true,
            Delivery::Pending => {}
            Delivery::Ready(r) => {
                // GUI가 결과를 저장한 직후 종료해도 다음 요청을 막지 않는다.
                let _ = cancel_request_at(&req_path, id);
                guard.armed = false;
                return Some(r);
            }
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
        match poll_delivery(dir, id) {
            Delivery::Ready(r) => return Some(r),
            Delivery::Indeterminate => indeterminate = true,
            Delivery::Pending => {}
        }
        let rec = policy::read_attempt_at(dir, id);
        // 손상된 기록이 사라져도 미전송으로 단정하지 않는다.
        if !indeterminate
            && rec.as_ref().is_ok_and(|r| {
                policy::after_timeout(r.as_ref()) == policy::AfterTimeout::NothingSent
            })
        {
            return (!cancel_outcome.confirmed_gone())
                .then(|| PaymentResult::cancel_unconfirmed(id));
        }
        let waited = SystemTime::now()
            .duration_since(late_start)
            .unwrap_or(late_wait);
        if waited >= late_wait {
            if let Delivery::Ready(r) = poll_delivery(dir, id) {
                return Some(r);
            }
            return Some(PaymentResult::still_sending(id, rec.ok().flatten()));
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
}
