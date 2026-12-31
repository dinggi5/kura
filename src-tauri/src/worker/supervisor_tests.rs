// 감독기 판정·지수 백오프·동기 중단 배리어와 실제 OS 자식 프로세스 정리 테스트.

use super::machine::{
    backoff_delay, evaluate_desired, Backoff, DaemonState, Desired, Inputs, StopReason,
    MAX_CRASH_RETRIES,
};
use super::pipes::{for_each_line, read_capped, Tail};
use super::process::{build_cli_command, ExitInfo, ManagedChild, ProcessHandle};
use super::supervisor::{Core, Host, Supervisor, BARRIER, HOLD_UPDATE};
use crate::policy::worker::{WorkerRunRecord, WorkerRunStatus, WorkerRunTrigger};
use std::io::{self, Cursor, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn runnable() -> Inputs {
    Inputs {
        rules: Ok((false, 1)),
        key_ready: true,
        binary: true,
        ..Inputs::default()
    }
}

#[test]
fn stop_reasons_follow_priority() {
    use StopReason::*;
    let stop = |f: &dyn Fn(&mut Inputs)| {
        let mut i = runnable();
        f(&mut i);
        evaluate_desired(&i)
    };
    assert_eq!(evaluate_desired(&runnable()), Desired::WantRun);
    let all_bad = |i: &mut Inputs| {
        i.exiting = true;
        i.locked = true;
        i.needs_setup = true;
        i.rules = Err("x".into());
        i.key_ready = false;
        i.binary = false;
    };
    assert_eq!(stop(&all_bad), Desired::Stop(Stopped));
    assert_eq!(
        stop(&|i| {
            all_bad(i);
            i.exiting = false;
        }),
        Desired::Stop(Locked)
    );
    assert_eq!(stop(&|i| i.needs_setup = true), Desired::Stop(Stopped));
    assert_eq!(
        stop(&|i| {
            i.rules = Err("broken".into());
            i.key_ready = false;
        }),
        Desired::Stop(IntegrityBroken {
            error: "broken".into()
        })
    );
    assert_eq!(stop(&|i| i.rules = Ok((true, 3))), Desired::Stop(Paused));
    assert_eq!(stop(&|i| i.rules = Ok((false, 0))), Desired::Stop(Stopped));
    assert_eq!(
        stop(&|i| {
            i.key_ready = false;
            i.binary = false;
        }),
        Desired::Stop(KeyMissing)
    );
    assert_eq!(stop(&|i| i.binary = false), Desired::Stop(BinaryMissing));
}

#[test]
fn backoff_retries_three_times_then_fails() {
    assert_eq!(
        (1..=3).map(backoff_delay).collect::<Vec<_>>(),
        [2, 4, 8].map(Duration::from_secs)
    );
    let now = Instant::now();
    let mut b = Backoff::default();
    for attempt in 1..=MAX_CRASH_RETRIES {
        let at = b.on_crash(Duration::from_secs(1), now).unwrap();
        assert_eq!(at - now, backoff_delay(attempt));
        assert_eq!(b.failures, attempt);
    }
    assert!(b.on_crash(Duration::from_secs(1), now).is_none());
    assert!(b.failed && b.retry_at.is_none());
    b.reset();
    assert_eq!((b.failures, b.failed), (0, false));
    // 오래 버틴 뒤의 종료는 연속 실패를 새로 센다.
    b.on_crash(Duration::from_secs(1), now);
    b.on_crash(Duration::from_secs(1), now);
    b.on_crash(Duration::from_secs(61), now);
    assert_eq!(b.failures, 1);
}

#[derive(Default)]
struct ProcState {
    exit: Option<i32>,
    terminated: bool,
}

struct MockChild {
    state: Arc<Mutex<ProcState>>,
    stdout: Option<Vec<u8>>,
    stderr: Option<Vec<u8>>,
}

impl ProcessHandle for MockChild {
    fn pid(&self) -> u32 {
        7
    }
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stdout
            .take()
            .map(|b| Box::new(Cursor::new(b)) as Box<dyn Read + Send>)
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stderr
            .take()
            .map(|b| Box::new(Cursor::new(b)) as Box<dyn Read + Send>)
    }
    fn try_wait(&mut self) -> io::Result<Option<ExitInfo>> {
        let s = self.state.lock().unwrap();
        Ok(match (s.exit, s.terminated) {
            (Some(code), _) => Some(ExitInfo { code: Some(code) }),
            (None, true) => Some(ExitInfo { code: None }),
            (None, false) => None,
        })
    }
    fn terminate(&mut self, _grace: Duration) {
        self.state.lock().unwrap().terminated = true;
    }
}

#[derive(Default)]
struct MockHost {
    inputs: Mutex<Option<Inputs>>,
    children: Mutex<Vec<Arc<Mutex<ProcState>>>>,
    stdout: Mutex<Vec<u8>>,
    stderr: Mutex<Vec<u8>>,
    records: Mutex<Vec<WorkerRunRecord>>,
}

impl Host for MockHost {
    fn inputs(&self) -> Inputs {
        self.inputs.lock().unwrap().clone().unwrap_or_else(runnable)
    }
    fn spawn(&self) -> io::Result<Box<dyn ProcessHandle>> {
        let state = Arc::new(Mutex::new(ProcState::default()));
        self.children.lock().unwrap().push(state.clone());
        Ok(Box::new(MockChild {
            state,
            stdout: Some(self.stdout.lock().unwrap().clone()),
            stderr: Some(self.stderr.lock().unwrap().clone()),
        }))
    }
    fn record(&self, record: WorkerRunRecord) {
        self.records.lock().unwrap().push(record);
    }
    fn status_changed(&self, _core: &Core) {}
}

impl MockHost {
    fn spawned(&self) -> usize {
        self.children.lock().unwrap().len()
    }
    fn child(&self, i: usize) -> Arc<Mutex<ProcState>> {
        self.children.lock().unwrap()[i].clone()
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "시간 초과: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn start(host: Arc<MockHost>) -> (Arc<Supervisor>, std::thread::JoinHandle<()>) {
    let sup = Arc::new(Supervisor::default());
    let (s, h) = (sup.clone(), host as Arc<dyn Host>);
    let join = std::thread::spawn(move || s.run(h));
    (sup, join)
}

fn record_line(rule_id: &str) -> Vec<u8> {
    let r = WorkerRunRecord {
        run_id: "r".into(),
        rule_id: rule_id.into(),
        rule_name: "Feed".into(),
        chain_id: 84_532,
        trigger: WorkerRunTrigger::Scheduled,
        started_at: 1,
        finished_at: 2,
        status: WorkerRunStatus::Ok,
        http_status: Some(200),
        paid_usdc: None,
        quoted_usdc: None,
        settlement_tx: None,
        body_sha256: None,
        changed: false,
        should_notify: false,
        summary: String::new(),
        detail: String::new(),
    };
    let mut line = serde_json::to_vec(&r).unwrap();
    line.push(b'\n');
    line
}

#[test]
fn crash_backs_off_then_restarts_and_manual_restart_clears_failures() {
    let host = Arc::new(MockHost::default());
    *host.stderr.lock().unwrap() = b"starting\nfatal: rpc down\n".to_vec();
    let (sup, join) = start(host.clone());
    wait_until("첫 실행", || host.spawned() == 1);
    assert_eq!(sup.core().state, DaemonState::Running);
    host.child(0).lock().unwrap().exit = Some(1);
    sup.wake();
    wait_until("백오프", || sup.core().state == DaemonState::Backoff);
    let core = sup.core();
    assert_eq!(core.failures, 1);
    assert_eq!(core.last_error.as_deref(), Some("fatal: rpc down"));
    assert!(core.retry_at.is_some());
    // 2초 뒤 스스로 다시 띄운다.
    wait_until("재시작 #1", || host.spawned() == 2);
    host.child(1).lock().unwrap().exit = Some(1);
    sup.wake();
    wait_until("두 번째 백오프", || sup.core().failures == 2);
    sup.restart_sync(Instant::now() + BARRIER);
    wait_until("수동 재시작", || host.spawned() == 3);
    wait_until("계수 초기화", || sup.core().failures == 0);
    sup.shutdown_sync(Instant::now() + BARRIER);
    join.join().unwrap();
    assert!(host.child(2).lock().unwrap().terminated);
}

#[test]
fn stop_barriers_return_after_the_child_is_gone() {
    let host = Arc::new(MockHost::default());
    let (sup, join) = start(host.clone());
    wait_until("첫 실행", || host.spawned() == 1);
    *host.inputs.lock().unwrap() = Some(Inputs {
        locked: true,
        ..runnable()
    });
    sup.barrier(Instant::now() + BARRIER);
    assert!(host.child(0).lock().unwrap().terminated);
    assert_eq!(sup.core().state, DaemonState::Locked);
    *host.inputs.lock().unwrap() = None;
    sup.wake();
    wait_until("잠금 해제 뒤 재기동", || host.spawned() == 2);
    // 업데이트 보류 중에는 조건이 맞아도 띄우지 않는다.
    sup.hold_sync(HOLD_UPDATE, Instant::now() + BARRIER);
    assert!(host.child(1).lock().unwrap().terminated);
    sup.wake();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(host.spawned(), 2);
    assert_eq!(sup.core().state, DaemonState::Stopped);
    sup.release(HOLD_UPDATE);
    wait_until("보류 해제", || host.spawned() == 3);
    sup.shutdown_sync(Instant::now() + BARRIER);
    join.join().unwrap();
    assert!(host.child(2).lock().unwrap().terminated);
}

#[test]
fn integrity_failure_stops_and_reports_the_reason() {
    let host = Arc::new(MockHost::default());
    let (sup, join) = start(host.clone());
    wait_until("첫 실행", || host.spawned() == 1);
    *host.inputs.lock().unwrap() = Some(Inputs {
        rules: Err("rules tampered".into()),
        ..runnable()
    });
    sup.barrier(Instant::now() + BARRIER);
    let core = sup.core();
    assert_eq!(core.state, DaemonState::IntegrityBroken);
    assert_eq!(core.last_error.as_deref(), Some("rules tampered"));
    assert!(host.child(0).lock().unwrap().terminated);
    // 복구되어 바로 다시 띄우면(failures == 0) 이전 무결성 오류가 지워진다.
    *host.inputs.lock().unwrap() = None;
    sup.barrier(Instant::now() + BARRIER);
    assert_eq!(sup.core().state, DaemonState::Running);
    assert!(sup.core().last_error.is_none());
    // 규칙 0건으로 정지해도 오류는 비어 있다.
    *host.inputs.lock().unwrap() = Some(Inputs {
        rules: Ok((false, 0)),
        ..runnable()
    });
    sup.barrier(Instant::now() + BARRIER);
    assert_eq!(sup.core().state, DaemonState::Stopped);
    assert!(sup.core().last_error.is_none());
    sup.shutdown_sync(Instant::now() + BARRIER);
    join.join().unwrap();
}

#[test]
fn nested_holds_stay_active_until_every_holder_releases() {
    let host = Arc::new(MockHost::default());
    let (sup, join) = start(host.clone());
    wait_until("첫 실행", || host.spawned() == 1);
    sup.hold_sync(HOLD_UPDATE, Instant::now() + BARRIER);
    sup.hold_sync(HOLD_UPDATE, Instant::now() + BARRIER);
    assert!(host.child(0).lock().unwrap().terminated);
    sup.release(HOLD_UPDATE);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(host.spawned(), 1, "남은 보류가 있으면 다시 띄우지 않는다");
    sup.release(HOLD_UPDATE);
    wait_until("모든 보류 해제 뒤 재기동", || host.spawned() == 2);
    sup.shutdown_sync(Instant::now() + BARRIER);
    join.join().unwrap();
}

#[test]
fn ndjson_records_are_forwarded_and_oversized_lines_dropped() {
    let host = Arc::new(MockHost::default());
    let mut out = record_line("a");
    out.extend(vec![b'x'; 70 * 1024]);
    out.push(b'\n');
    out.extend(b"not json\n");
    out.extend(record_line("b"));
    *host.stdout.lock().unwrap() = out;
    let (sup, join) = start(host.clone());
    wait_until("기록 2건", || host.records.lock().unwrap().len() == 2);
    let ids: Vec<String> = host
        .records
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.rule_id.clone())
        .collect();
    assert_eq!(ids, ["a", "b"]);
    sup.shutdown_sync(Instant::now() + BARRIER);
    join.join().unwrap();
}

#[test]
fn pipe_helpers_bound_memory() {
    let mut lines = Vec::new();
    let input = b"short\nxxxxxxxxxxxxxxxxxxxx\nlast".to_vec();
    for_each_line(Cursor::new(input), 8, |l| lines.push(l.to_vec()));
    assert_eq!(lines, [b"short".to_vec(), b"last".to_vec()]);
    assert_eq!(read_capped(Cursor::new(vec![1u8; 10_000]), 100).len(), 100);
    let mut tail = Tail::default();
    tail.push(&vec![b'a'; 8 * 1024]);
    tail.push(b"\nerror: \x1b[31mboom\n\n");
    assert_eq!(tail.last_line().as_deref(), Some("error: [31mboom"));
}

#[test]
fn cli_command_drops_override_env_and_sets_language() {
    let cmd = build_cli_command(std::path::Path::new("kura-cli"), &["worker", "daemon"]);
    let envs: Vec<_> = cmd.get_envs().collect();
    assert!(envs.contains(&(std::ffi::OsStr::new("KURA_CHAIN_ID"), None)));
    assert!(envs.contains(&(std::ffi::OsStr::new("KURA_AGENT"), None)));
    assert!(envs.iter().any(|(k, v)| *k == "KURA_LANG" && v.is_some()));
    assert_eq!(cmd.get_args().count(), 2);
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: 신호 0은 존재 확인만 한다.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(unix)]
#[test]
fn terminate_kills_the_whole_process_group() {
    let mut cmd = std::process::Command::new("sh");
    cmd.args(["-c", "sleep 30 & echo $!; wait"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped());
    let mut child = ManagedChild::spawn(cmd).unwrap();
    let mut out = child.take_stdout().unwrap();
    let mut buf = [0u8; 32];
    let n = out.read(&mut buf).unwrap();
    let grandchild: i32 = std::str::from_utf8(&buf[..n])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(grandchild));
    child.terminate(Duration::from_millis(500));
    assert!(child.try_wait().unwrap().is_some());
    wait_until("손자 프로세스 종료", || !alive(grandchild));
}

#[cfg(unix)]
#[test]
fn terminate_escalates_when_sigterm_is_ignored_and_drop_cleans_up() {
    let mut cmd = std::process::Command::new("sh");
    cmd.args(["-c", "trap '' TERM; echo ready; while :; do sleep 1; done"])
        .stdout(std::process::Stdio::piped());
    let mut child = ManagedChild::spawn(cmd).unwrap();
    let mut out = child.take_stdout().unwrap();
    let mut buf = [0u8; 8];
    let _ = out.read(&mut buf).unwrap();
    let started = Instant::now();
    child.terminate(Duration::from_millis(200));
    assert!(child.try_wait().unwrap().is_some());
    assert!(started.elapsed() < Duration::from_secs(3));

    let mut cmd = std::process::Command::new("sleep");
    cmd.arg("30");
    let child = ManagedChild::spawn(cmd).unwrap();
    let pid = child.pid() as i32;
    drop(child);
    assert!(!alive(pid));
}

#[cfg(windows)]
#[test]
fn terminate_closes_the_job_on_windows() {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "ping -n 30 127.0.0.1 >NUL"]);
    let mut child = ManagedChild::spawn(cmd).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    child.terminate(Duration::from_millis(200));
    assert!(child.try_wait().unwrap().is_some());
}
