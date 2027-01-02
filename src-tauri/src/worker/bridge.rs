// 명령 바 1회 실행 브리지와 `kura-worker` 키·위임장 연동.
// 1회 실행도 데몬과 같은 프로세스 격리를 쓰고, 잠금·업데이트·종료·봉인 격리 신호에 즉시 끊는다.

use super::pipes::{drain_tail, read_capped, Tail};
use super::process::ProcessSpawner;
use super::storage::{self, RulesIntegrity};
use crate::agents::{self, keys};
use crate::chain::active_chain;
use crate::finance::{GateError, GatePhase, FINANCE_GATE};
use crate::i18n::{tf, ts};
use crate::policy::worker::{rule_id_ok, WorkerRule, WorkerRunRecord, WorkerRunTrigger};
use crate::policy::WORKER_AGENT_ID;
use alloy::primitives::hex;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 자율 승인(최대 30초)과 결제 후 API 응답 대기(최대 180초)를 덮는 상한.
const HEADLESS_TIMEOUT: Duration = Duration::from_secs(240);
/// 사람 승인 창(최대 5분)과 결제 후 API 응답 대기(최대 180초)를 덮는 상한.
const MANUAL_TIMEOUT: Duration = Duration::from_secs(510);
const STDOUT_MAX: usize = 256 * 1024;
const POLL: Duration = Duration::from_millis(25);
const KILL_GRACE: Duration = Duration::from_millis(500);

#[derive(Default)]
struct OnceState {
    active: bool,
    child: bool,
    cancel: bool,
    holds: u32,
    shutdown: bool,
}

static ONCE: Mutex<OnceState> = Mutex::new(OnceState {
    active: false,
    child: false,
    cancel: false,
    holds: 0,
    shutdown: false,
});
static ONCE_CV: Condvar = Condvar::new();

fn once() -> MutexGuard<'static, OnceState> {
    ONCE.lock().unwrap_or_else(|e| e.into_inner())
}

/// 1회 실행 단일 슬롯. 놓으면 대기 중인 중단 요청을 깨운다.
pub(super) struct OnceGuard;

impl OnceGuard {
    pub(super) fn acquire() -> Result<Self, String> {
        let mut s = once();
        if s.holds > 0 || s.shutdown {
            return Err(stopped());
        }
        if s.active {
            return Err(ts!(
                "다른 규칙을 실행하고 있습니다 — 끝난 뒤 다시 시도해 주십시오.",
                "Another rule is running — try again when it finishes."
            )
            .into());
        }
        s.active = true;
        s.child = false;
        s.cancel = false;
        Ok(Self)
    }
}

impl Drop for OnceGuard {
    fn drop(&mut self) {
        let mut s = once();
        s.active = false;
        s.child = false;
        s.cancel = false;
        ONCE_CV.notify_all();
    }
}

pub(super) fn once_active() -> bool {
    once().active
}

/// 진행 중인 1회 실행에 중단을 알린다(비차단).
pub(super) fn cancel_once() {
    let mut s = once();
    if s.active {
        s.cancel = true;
    }
}

/// 보류가 걸려 있는 동안 신규 1회 실행 진입을 막고, 실행 중인 1회 자식은 중단시킨다.
pub(super) fn hold_once() {
    let mut s = once();
    s.holds = s.holds.saturating_add(1);
    if s.active {
        s.cancel = true;
    }
}

pub(super) fn release_once_hold() {
    let mut s = once();
    s.holds = s.holds.saturating_sub(1);
}

pub(super) fn shutdown_once() {
    let mut s = once();
    s.shutdown = true;
    if s.active {
        s.cancel = true;
    }
}

/// 1회 실행 자식이 정리될 때까지 기다린다.
pub(super) fn wait_once(deadline: Instant) {
    let s = once();
    let wait = deadline.saturating_duration_since(Instant::now());
    let _ = ONCE_CV.wait_timeout_while(s, wait, |s| s.child);
}

fn stopped() -> String {
    ts!(
        "잠금·업데이트·종료 때문에 실행을 중단했습니다.",
        "The run was stopped because of a lock, update, or shutdown."
    )
    .into()
}

/// 실행 중에도 계속 확인하는 앱 상태(파일을 읽지 않는 값만).
fn gate_open() -> Result<(), String> {
    if FINANCE_GATE.is_installing_or_restarting() {
        return Err(GateError::Restarting.user_message());
    }
    match FINANCE_GATE.phase() {
        Ok(GatePhase::Exiting) => return Err(GateError::Exiting.user_message()),
        Err(e) => return Err(e.user_message()),
        Ok(_) => {}
    }
    if FINANCE_GATE.is_emergency_locked() {
        return Err(GateError::EmergencyLocked.user_message());
    }
    if FINANCE_GATE.seal_blocked() {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    Ok(())
}

/// 키 파일과 봉인 등록부가 같은 주소를 가리키는지.
pub(super) fn worker_key_ready() -> bool {
    let Ok(Some(signer)) = keys::read_key(WORKER_AGENT_ID) else {
        return false;
    };
    agents::registered_address(WORKER_AGENT_ID) == Some(hex::encode_prefixed(signer.address()))
}

/// 실행 전 확인: 앱 상태 · 규칙 무결성 · 일시정지(무인) · 같은 네트워크 · 워커 키.
pub(super) fn prepare_once(
    rule_id: &str,
    headless: bool,
    password: Option<String>,
) -> Result<WorkerRule, String> {
    gate_open()?;
    if crate::lock::is_locked() {
        return Err(GateError::EmergencyLocked.user_message());
    }
    if !rule_id_ok(rule_id) {
        return Err(tf!(
            "규칙 ID가 올바르지 않습니다: {rule_id}",
            "Invalid rule ID: {rule_id}"
        ));
    }
    let file = match storage::load_verified_rules() {
        RulesIntegrity::Verified(f) => f,
        RulesIntegrity::Fresh => return Err(not_found(rule_id)),
        RulesIntegrity::Tampered => return Err(storage::tampered()),
        RulesIntegrity::StoreUnavailable(e) => return Err(e),
    };
    if headless && file.paused {
        return Err(super::paused_message());
    }
    let rule = file
        .rules
        .into_iter()
        .find(|r| r.id == rule_id)
        .ok_or_else(|| not_found(rule_id))?;
    if rule.chain_id != active_chain().chain_id {
        return Err(ts!(
            "다른 네트워크의 규칙이라 실행하지 않았습니다.",
            "This rule belongs to another network, so it wasn't run."
        )
        .into());
    }
    // 이미 등록된 키와 맞으면 비밀번호 없이 바로 돌아온다.
    agents::ensure_key(WORKER_AGENT_ID, password)?;
    Ok(rule)
}

fn not_found(id: &str) -> String {
    tf!("규칙을 찾지 못했습니다: {id}", "Rule not found: {id}")
}

/// 자식을 띄워 끝날 때까지 지켜본다. 결과 JSON은 종료 코드와 무관하게 먼저 읽는다.
pub(super) fn run_child(
    spawner: &dyn ProcessSpawner,
    rule_id: &str,
    headless: bool,
    fresh: bool,
    timeout: Duration,
) -> Result<WorkerRunRecord, String> {
    {
        let mut s = once();
        if s.cancel {
            return Err(stopped());
        }
        s.child = true;
    }
    let since = crate::store::now_secs();
    // 서명을 보낸 뒤 끊겼으면 «실행 중단» 오류로 덮지 않고 결제 가능성을 담은 기록을 돌려준다.
    let result = watch(spawner, rule_id, headless, fresh, timeout).or_else(|e| {
        storage::recover_interrupted(|s| {
            s.trigger == WorkerRunTrigger::Manual && s.rule_id == rule_id && s.started_at >= since
        })
        .pop()
        .ok_or(e)
    });
    once().child = false;
    ONCE_CV.notify_all();
    result
}

fn watch(
    spawner: &dyn ProcessSpawner,
    rule_id: &str,
    headless: bool,
    fresh: bool,
    timeout: Duration,
) -> Result<WorkerRunRecord, String> {
    let mut args = vec!["worker", "run", rule_id, "--json"];
    if headless {
        args.push("--headless");
    }
    if fresh {
        args.push("--fresh");
    }
    let mut child = spawner.spawn(&args).map_err(|e| {
        tf!(
            "워커를 실행하지 못했습니다: {e}",
            "Couldn't start the worker: {e}"
        )
    })?;
    let out = child
        .take_stdout()
        .map(|r| std::thread::spawn(move || read_capped(r, STDOUT_MAX)));
    let tail = Arc::new(Mutex::new(Tail::default()));
    let err = child.take_stderr().map(|r| {
        let tail = tail.clone();
        std::thread::spawn(move || drain_tail(r, tail))
    });
    let deadline = Instant::now() + timeout;
    let abort = loop {
        match child.try_wait() {
            Ok(Some(_)) => break None,
            Ok(None) => {}
            Err(e) => break Some(e.to_string()),
        }
        if once().cancel {
            break Some(stopped());
        }
        if let Err(e) = gate_open() {
            break Some(e);
        }
        if Instant::now() >= deadline {
            break Some(
                ts!(
                    "워커 실행이 시간 안에 끝나지 않아 중단했습니다.",
                    "The worker run took too long, so it was stopped."
                )
                .into(),
            );
        }
        std::thread::sleep(POLL);
    };
    if let Some(reason) = abort {
        child.terminate(KILL_GRACE);
        return Err(reason);
    }
    let stdout = out.and_then(|h| h.join().ok()).unwrap_or_default();
    if let Some(h) = err {
        let _ = h.join();
    }
    parse_record(&stdout, rule_id).ok_or_else(|| {
        let why = tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_line()
            .unwrap_or_default();
        tf!(
            "워커 실행 결과를 읽지 못했습니다. {why}",
            "Couldn't read the worker result. {why}"
        )
        .trim_end()
        .to_string()
    })
}

/// 실행 기록 JSON 한 건. 다른 규칙의 기록이면 받지 않는다.
pub(super) fn parse_record(stdout: &[u8], rule_id: &str) -> Option<WorkerRunRecord> {
    let text = std::str::from_utf8(stdout).ok()?.trim();
    let start = text.find('{')?;
    serde_json::from_str::<WorkerRunRecord>(&text[start..])
        .ok()
        .filter(|r| r.rule_id == rule_id)
}

/// 1회 실행 전체(차단 구간). 슬롯을 먼저 잡아 중복 실행을 막는다.
pub(super) fn run_once_blocking(
    spawner: &dyn ProcessSpawner,
    rule_id: &str,
    headless: bool,
    fresh: bool,
    password: Option<String>,
) -> Result<WorkerRunRecord, String> {
    let _slot = OnceGuard::acquire()?;
    prepare_once(rule_id, headless, password)?;
    let timeout = if headless {
        HEADLESS_TIMEOUT
    } else {
        MANUAL_TIMEOUT
    };
    run_child(spawner, rule_id, headless, fresh, timeout)
}
