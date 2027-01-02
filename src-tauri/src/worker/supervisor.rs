// 워커 데몬 감독 — 판정(`machine`)에 따라 `kura-cli worker daemon`을 띄우고 거두는 백그라운드 루프.
// 잠금·업데이트·종료 신호는 조건 변수로 즉시 깨우고, 동기 중단은 자식이 실제로 끝난 뒤에만 돌아온다.

use super::machine::{
    active_interval_rules, evaluate_desired, state_of, Backoff, DaemonState, Desired, Inputs,
    StopReason, HEALTHY_UPTIME_SECS,
};
use super::pipes::{drain_tail_notify, for_each_line, Tail};
use super::process::{CliSpawner, ProcessHandle, ProcessSpawner};
use super::storage::RulesIntegrity;
use crate::finance::{GatePhase, FINANCE_GATE};
use crate::policy::worker::WorkerRunRecord;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(super) const DAEMON_ARGS: [&str; 3] = ["worker", "daemon", "--json"];
/// 실행 중 무결성·잠금·자식 생사를 다시 보는 주기.
const POLL: Duration = Duration::from_secs(2);
/// 데몬은 SIGTERM에 진행 중인 실행을 마무리하려 하므로 짧게 기다린 뒤 강제 종료한다.
const STOP_GRACE: Duration = Duration::from_secs(2);
pub(super) const BARRIER: Duration = Duration::from_millis(3500);
const STDOUT_LINE_MAX: usize = 64 * 1024;

pub(super) const HOLD_UPDATE: usize = 0;
pub(super) const HOLD_KEY: usize = 1;
pub(super) const HOLD_RESET: usize = 2;
const HOLD_RESTART: usize = 3;
const HOLD_SLOTS: usize = 4;
const STDERR_FLUSH_WAIT: Duration = Duration::from_millis(200);

/// 화면에 내보내는 감독 상태.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Core {
    pub(super) state: DaemonState,
    pub(super) pid: Option<u32>,
    pub(super) started_at: Option<u64>,
    pub(super) failures: u32,
    pub(super) retry_at: Option<u64>,
    pub(super) last_error: Option<String>,
}

/// 감독기가 바깥 세계와 닿는 지점. 운영은 앱 핸들, 테스트는 모의 구현을 쓴다.
pub(super) trait Host: Send + Sync {
    fn inputs(&self) -> Inputs;
    fn spawn(&self) -> io::Result<Box<dyn ProcessHandle>>;
    fn record(&self, record: WorkerRunRecord);
    fn status_changed(&self, core: &Core);
    /// 실행 중이던 데몬을 감독기가 내린 직후.
    fn stopped(&self) {}
}

#[derive(Default)]
struct Control {
    wake: bool,
    shutdown: bool,
    holds: [u32; HOLD_SLOTS],
    reset: bool,
    stop_req: u64,
    stop_done: u64,
    exited: bool,
    core: Core,
}

impl Control {
    fn any_hold(&self) -> bool {
        self.holds.iter().any(|&n| n > 0)
    }
}

#[derive(Default)]
pub(super) struct Supervisor {
    ctrl: Mutex<Control>,
    cv: Condvar,
}

struct Live {
    child: Box<dyn ProcessHandle>,
    since: Instant,
    started_at: u64,
    tail: Arc<Mutex<Tail>>,
    stderr_done: Option<Arc<(Mutex<bool>, Condvar)>>,
}

impl Live {
    fn start(mut child: Box<dyn ProcessHandle>, host: &Arc<dyn Host>) -> Self {
        let tail = Arc::new(Mutex::new(Tail::default()));
        if let Some(out) = child.take_stdout() {
            let host = host.clone();
            std::thread::spawn(move || {
                for_each_line(out, STDOUT_LINE_MAX, |line| {
                    if let Ok(record) = serde_json::from_slice::<WorkerRunRecord>(line) {
                        host.record(record);
                    }
                })
            });
        }
        let stderr_done = child.take_stderr().map(|err| {
            let tail = tail.clone();
            let done = Arc::new((Mutex::new(false), Condvar::new()));
            let d = done.clone();
            std::thread::spawn(move || drain_tail_notify(err, tail, d));
            done
        });
        Self {
            child,
            since: Instant::now(),
            started_at: crate::store::now_secs(),
            tail,
            stderr_done,
        }
    }

    fn last_error(&self) -> Option<String> {
        if let Some(done) = &self.stderr_done {
            let g = done.0.lock().unwrap_or_else(|e| e.into_inner());
            let _ = done.1.wait_timeout_while(g, STDERR_FLUSH_WAIT, |d| !*d);
        }
        self.tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_line()
    }
}

impl Supervisor {
    fn lock(&self) -> MutexGuard<'_, Control> {
        self.ctrl.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn signal(&self, f: impl FnOnce(&mut Control)) {
        let mut c = self.lock();
        f(&mut c);
        c.wake = true;
        self.cv.notify_all();
    }

    /// 비차단으로 다시 판정하게 한다.
    pub(super) fn wake(&self) {
        self.signal(|_| {});
    }

    /// 연속 실패를 지우고 다시 판정한다(수동 재시작·규칙 변경·일시정지 해제).
    pub(super) fn reset_and_wake(&self) {
        self.signal(|c| c.reset = true);
    }

    pub(super) fn release(&self, slot: usize) {
        self.signal(|c| c.holds[slot] = c.holds[slot].saturating_sub(1));
    }

    /// 플래그를 바꾼 뒤 감독기가 한 바퀴 돌아 자식을 정리할 때까지(최대 `deadline`) 기다린다.
    fn stop_sync(&self, deadline: Instant, f: impl FnOnce(&mut Control)) {
        let mut c = self.lock();
        f(&mut c);
        c.stop_req += 1;
        let want = c.stop_req;
        c.wake = true;
        self.cv.notify_all();
        let wait = deadline.saturating_duration_since(Instant::now());
        let _ = self
            .cv
            .wait_timeout_while(c, wait, |c| c.stop_done < want && !c.exited);
    }

    /// 상태는 이미 바뀌었고(예: 긴급 잠금) 감독기가 그 판정으로 자식을 내릴 때까지만 기다린다.
    pub(super) fn barrier(&self, deadline: Instant) {
        self.stop_sync(deadline, |_| {});
    }

    pub(super) fn hold_sync(&self, slot: usize, deadline: Instant) {
        self.stop_sync(deadline, |c| c.holds[slot] = c.holds[slot].saturating_add(1));
    }

    /// 보류로 자식을 내린 뒤, 보류 해제와 계수 초기화를 한 번에 알린다.
    pub(super) fn restart_sync(&self, deadline: Instant) {
        self.hold_sync(HOLD_RESTART, deadline);
        self.signal(|c| {
            c.holds[HOLD_RESTART] = c.holds[HOLD_RESTART].saturating_sub(1);
            c.reset = true;
        });
    }

    pub(super) fn shutdown_sync(&self, deadline: Instant) {
        self.stop_sync(deadline, |c| c.shutdown = true);
    }

    pub(super) fn core(&self) -> Core {
        self.lock().core.clone()
    }

    /// 감독 루프. 종료 신호를 받을 때까지 돌아오지 않는다.
    pub(super) fn run(&self, host: Arc<dyn Host>) {
        let mut live: Option<Live> = None;
        let mut backoff = Backoff::default();
        let mut last_error: Option<String> = None;
        let mut published: Option<Core> = None;
        loop {
            let (shutdown, held, req, reset) = {
                let mut c = self.lock();
                c.wake = false;
                (
                    c.shutdown,
                    c.any_hold(),
                    c.stop_req,
                    std::mem::take(&mut c.reset),
                )
            };
            if reset {
                backoff.reset();
                last_error = None;
            }
            let desired = if shutdown || held {
                Desired::Stop(StopReason::Stopped)
            } else {
                evaluate_desired(&host.inputs())
            };
            let state = match &desired {
                Desired::Stop(reason) => {
                    if let Some(mut l) = live.take() {
                        l.child.terminate(STOP_GRACE);
                        host.stopped();
                    }
                    match reason {
                        StopReason::IntegrityBroken { error } => last_error = Some(error.clone()),
                        _ => last_error = None,
                    }
                    state_of(reason)
                }
                Desired::WantRun => drive(&mut live, &mut backoff, &mut last_error, &host),
            };
            let now = Instant::now();
            let core = Core {
                state,
                pid: live.as_ref().map(|l| l.child.pid()),
                started_at: live.as_ref().map(|l| l.started_at),
                failures: backoff.failures,
                retry_at: backoff
                    .retry_at
                    .filter(|_| state == DaemonState::Backoff)
                    .map(|at| {
                        crate::store::now_secs() + at.saturating_duration_since(now).as_secs()
                    }),
                last_error: last_error.clone(),
            };
            let wait = backoff
                .retry_at
                .filter(|_| state == DaemonState::Backoff)
                .map_or(POLL, |at| at.saturating_duration_since(now).min(POLL));
            {
                let mut c = self.lock();
                c.stop_done = c.stop_done.max(req);
                c.core = core.clone();
                if shutdown {
                    c.exited = true;
                }
                self.cv.notify_all();
            }
            if published.as_ref() != Some(&core) {
                host.status_changed(&core);
                published = Some(core);
            }
            if shutdown {
                return;
            }
            let c = self.lock();
            let _ = self.cv.wait_timeout_while(c, wait, |c| !c.wake);
        }
    }
}

/// 실행해야 하는 동안의 한 걸음: 생사 확인 → 크래시 계수 → 백오프 대기 → 재기동.
fn drive(
    live: &mut Option<Live>,
    backoff: &mut Backoff,
    last_error: &mut Option<String>,
    host: &Arc<dyn Host>,
) -> DaemonState {
    let now = Instant::now();
    if let Some(l) = live.as_mut() {
        let exit = match l.child.try_wait() {
            Ok(None) => {
                if (backoff.failures > 0 || last_error.is_some())
                    && l.since.elapsed().as_secs() >= HEALTHY_UPTIME_SECS
                {
                    backoff.failures = 0;
                    *last_error = None;
                }
                return DaemonState::Running;
            }
            Ok(Some(exit)) => exit
                .code
                .map_or_else(|| "signal".to_string(), |c| c.to_string()),
            Err(e) => e.to_string(),
        };
        let mut l = live.take().expect("live child");
        l.child.terminate(Duration::ZERO);
        host.stopped();
        *last_error = Some(l.last_error().unwrap_or_else(|| exited(&exit)));
        return crashed(backoff, l.since.elapsed(), now);
    }
    if backoff.failed {
        return DaemonState::Failed;
    }
    if backoff.retry_at.is_some_and(|at| at > now) {
        return DaemonState::Backoff;
    }
    match host.spawn() {
        Ok(child) => {
            backoff.retry_at = None;
            if backoff.failures == 0 {
                *last_error = None;
            }
            *live = Some(Live::start(child, host));
            DaemonState::Running
        }
        Err(e) => {
            *last_error = Some(e.to_string());
            crashed(backoff, Duration::ZERO, now)
        }
    }
}

fn crashed(backoff: &mut Backoff, uptime: Duration, now: Instant) -> DaemonState {
    match backoff.on_crash(uptime, now) {
        Some(_) => DaemonState::Backoff,
        None => DaemonState::Failed,
    }
}

fn exited(code: &str) -> String {
    crate::i18n::tf!(
        "워커 데몬이 예기치 않게 종료되었습니다(종료 코드 {code}).",
        "The worker daemon exited unexpectedly (exit code {code})."
    )
}

/// 운영 감독기의 바깥 세계: 앱 상태 판정 · `kura-cli` 실행 · 이벤트 송출.
pub(super) struct AppHost(pub(super) tauri::AppHandle);

impl Host for AppHost {
    fn inputs(&self) -> Inputs {
        gather()
    }
    fn spawn(&self) -> std::io::Result<Box<dyn ProcessHandle>> {
        CliSpawner.spawn(&DAEMON_ARGS)
    }
    fn record(&self, record: WorkerRunRecord) {
        super::status::publish_record(&self.0, &record);
    }
    fn stopped(&self) {
        for record in super::storage::recover_scheduled() {
            self.record(record);
        }
    }
    fn status_changed(&self, core: &Core) {
        use tauri::Emitter;
        let _ = self
            .0
            .emit("worker://status", super::status::status_view(core.clone()));
    }
}

/// 감독 판정 입력을 모은다. 앞 조건이 멈춤을 정하면 비싼 확인(봉인·키·바이너리)은 건너뛴다.
fn gather() -> Inputs {
    let exiting = FINANCE_GATE.is_installing_or_restarting()
        || matches!(FINANCE_GATE.phase(), Ok(GatePhase::Exiting) | Err(_));
    let locked = crate::lock::is_locked() || FINANCE_GATE.seal_blocked();
    let mut inputs = Inputs {
        exiting,
        locked,
        ..Inputs::default()
    };
    if exiting || locked {
        return inputs;
    }
    inputs.needs_setup = crate::wallet::needs_setup();
    if inputs.needs_setup {
        return inputs;
    }
    let chain_id = crate::chain::active_chain().chain_id;
    inputs.rules = match super::storage::load_verified_rules() {
        RulesIntegrity::Fresh => Ok((false, 0)),
        RulesIntegrity::Verified(f) => Ok((f.paused, active_interval_rules(&f.rules, chain_id))),
        RulesIntegrity::Tampered => Err(super::storage::tampered()),
        RulesIntegrity::StoreUnavailable(e) => Err(e),
    };
    if matches!(inputs.rules, Ok((false, n)) if n > 0) {
        inputs.key_ready = super::bridge::worker_key_ready();
        inputs.binary = super::process::resolve_cli_binary().is_some();
    }
    inputs
}
