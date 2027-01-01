// 격리 자동화 워커의 앱 쪽 — 규칙 저장(무결성 고정), `kura-cli worker daemon` 감독, 1회 실행 브리지.
// 키·비밀번호는 앱만 다루고, 워커 프로세스는 등록된 `kura-worker` 키로 서명한 요청만 보낼 수 있다.

mod bridge;
pub(crate) mod commands;
mod machine;
mod pipes;
mod process;
mod rules;
mod status;
mod storage;
mod supervisor;
#[cfg(test)]
mod supervisor_tests;
#[cfg(test)]
mod tests;

use crate::policy::worker::{NotifyPolicy, WorkerTarget, WorkerTrigger};
use serde::Deserialize;
pub(crate) use status::{WorkerRulesView, WorkerRunsView, WorkerStatusView};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use storage::RulesIntegrity;
use supervisor::{Core, Host, Supervisor, BARRIER, HOLD_UPDATE};

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkerRuleInput {
    #[serde(default)]
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) chain_id: Option<u64>,
    pub(crate) trigger: WorkerTrigger,
    pub(crate) target: WorkerTarget,
    pub(crate) max_price_usdc: String,
    pub(crate) notify: NotifyPolicy,
    #[serde(default)]
    pub(crate) memo: Option<String>,
}

static SUPERVISOR: OnceLock<Arc<Supervisor>> = OnceLock::new();

/// 앱 시작 시 한 번 감독 스레드를 띄운다.
pub(crate) fn spawn_supervisor(app: tauri::AppHandle) {
    let sup = Arc::new(Supervisor::default());
    if SUPERVISOR.set(sup.clone()).is_err() {
        return;
    }
    let host: Arc<dyn Host> = Arc::new(supervisor::AppHost(app));
    let spawned = std::thread::Builder::new()
        .name("kura-worker-supervisor".into())
        .spawn(move || sup.run(host));
    if let Err(e) = spawned {
        eprintln!("[kura] 워커 감독 스레드를 시작하지 못했습니다: {e}");
    }
}

/// 조건이 바뀌었을 수 있으니 다시 판정하게 한다(비차단).
pub(crate) fn reconcile() {
    if let Some(s) = SUPERVISOR.get() {
        s.wake();
    }
}

fn reset_and_reconcile() {
    if let Some(s) = SUPERVISOR.get() {
        s.reset_and_wake();
    }
}

/// 데몬을 내렸다가 연속 실패 계수를 지우고 다시 띄운다(1회 실행은 건드리지 않는다).
fn restart() {
    if let Some(s) = SUPERVISOR.get() {
        s.restart_sync(Instant::now() + BARRIER);
    }
}

fn core() -> Core {
    SUPERVISOR.get().map(|s| s.core()).unwrap_or_default()
}

/// 데몬과 1회 실행을 함께 멈추고 실제로 끝날 때까지(최대 3.5초) 기다린다.
fn stop_all(once_stop: impl FnOnce(), apply: impl FnOnce(&Supervisor, Instant)) {
    let deadline = Instant::now() + BARRIER;
    once_stop();
    if let Some(s) = SUPERVISOR.get() {
        apply(s, deadline);
    }
    bridge::wait_once(deadline);
}

/// 긴급 잠금 직후: 잠금 상태는 이미 기록됐으므로 감독기가 한 바퀴 돌며 멈춘다.
pub(crate) fn stop_for_lock() {
    stop_all(bridge::cancel_once, |s, d| s.barrier(d));
}

/// 업데이트 설치 전: 설치가 끝나거나 실패를 알릴 때까지 데몬·1회 실행을 모두 막는다.
pub(crate) fn stop_for_update() {
    stop_all(bridge::hold_once, |s, d| s.hold_sync(HOLD_UPDATE, d));
}

pub(crate) fn resume_after_failed_update() {
    bridge::release_once_hold();
    if let Some(s) = SUPERVISOR.get() {
        s.release(HOLD_UPDATE);
    }
}

/// 봉인 변경 콜백 안에서 불리므로 기다리지 않고 신호만 보낸다(봉인 잠금 교착 방지).
pub(crate) fn stop_for_seal() {
    bridge::cancel_once();
    reconcile();
}

/// 앱 종료: 감독 루프를 끝내고 자식을 정리한다.
pub(crate) fn shutdown_blocking() {
    stop_all(bridge::shutdown_once, |s, d| s.shutdown_sync(d));
}

/// 보유 동안 데몬과 신규 1회 실행을 모두 막는 RAII 보류(키 회수·규칙 초기화).
struct Hold(usize);

impl Hold {
    fn new(slot: usize) -> Self {
        stop_all(bridge::hold_once, |s, d| s.hold_sync(slot, d));
        Self(slot)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        bridge::release_once_hold();
        if let Some(s) = SUPERVISOR.get() {
            s.release(self.0);
        }
    }
}

/// 잠금 때문에 보류한 예약 실행을 데몬이 바로 이어서 돌리게 알린다. 실패해도 다음 주기에 실행된다.
pub(crate) fn on_session_unlocked() {
    let signalled = crate::store::data_dir()
        .and_then(|dir| crate::policy::worker::signal_worker_unlock_in(&dir));
    if let Err(e) = signalled {
        eprintln!("[kura] 워커에 잠금 해제를 알리지 못했습니다: {e}");
    }
}

/// 일반 AI 연결 커맨드에서 `kura-worker` 키를 발급·복구했을 때 감독기 실패 계수를 풀고 다시 판정한다.
pub(crate) fn on_worker_key_ensured() {
    reset_and_reconcile();
}

/// 일반 AI 연결 커맨드에서 `kura-worker` 키를 회수할 때도 데몬·1회 실행을 먼저 보류한다.
pub(crate) fn revoke_key_with_hold(password: Option<String>) -> Result<(), String> {
    let result = commands::revoke_worker_key_inner(password);
    reconcile();
    result
}

/// 결제 관문에서 확인한 워커 규칙 상태.
pub(crate) enum WorkerRulesGate {
    Ok,
    Paused(String),
    Blocked(String),
}

pub(super) fn paused_message() -> String {
    crate::i18n::ts!(
        "자동화가 일시정지되어 무인 결제를 하지 않았습니다.",
        "Automation is paused, so no unattended payment was made."
    )
    .into()
}

/// `kura-worker` 요청의 규칙 무결성·일시정지 관문(무인·자율·사전 거절 공통).
pub(crate) fn check_rules_gate() -> WorkerRulesGate {
    match storage::load_verified_rules() {
        RulesIntegrity::Fresh => WorkerRulesGate::Ok,
        RulesIntegrity::Verified(f) if !f.paused => WorkerRulesGate::Ok,
        RulesIntegrity::Verified(_) => {
            reconcile();
            WorkerRulesGate::Paused(paused_message())
        }
        RulesIntegrity::Tampered => {
            reconcile();
            WorkerRulesGate::Blocked(storage::tampered())
        }
        RulesIntegrity::StoreUnavailable(e) => {
            reconcile();
            WorkerRulesGate::Blocked(e)
        }
    }
}

/// 무인 결제 관문의 이중 방어: 규칙이 변조·일시정지 상태면 결제하지 않는다.
pub(crate) fn verify_rules_for_headless() -> Result<(), String> {
    match check_rules_gate() {
        WorkerRulesGate::Ok => Ok(()),
        WorkerRulesGate::Paused(reason) | WorkerRulesGate::Blocked(reason) => Err(reason),
    }
}
