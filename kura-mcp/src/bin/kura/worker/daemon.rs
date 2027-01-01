// 워커 상주 루프. 한 번에 한 규칙만 실행하고, 다음 예정은 완료 시각에서 다시 센다.
// 규칙 파일을 읽지 못하면 아무것도 실행하지 않고 기다린다(fail-closed).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, TryLockError};
use std::hash::BuildHasher;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use kura_mcp::agent::{clear_alive_for, write_alive_for};
use kura_mcp::chain::active_chain;
use kura_mcp::i18n::lang;
use kura_mcp::payment::now_secs;
use kura_mcp::policy::worker::{
    due_after_repeat_block, next_due_after_run, next_due_rule, next_wakeup_secs,
    open_lock_nofollow, read_worker_rules_in, read_worker_runs_in, read_worker_unlock_in,
    recover_interrupted_runs_in, sync_schedules, RuleSchedule, WorkerRunRecord, WorkerRunStatus,
    WorkerRunTrigger, HEADLESS_REPEAT_PREFIX, WORKER_DAEMON_LOCK_FILE,
};
use kura_mcp::policy::WORKER_AGENT_ID;
use kura_mcp::{tf, ts};
use tokio::sync::Notify;

use crate::format::print_json;

/// 규칙 변경·일시정지·네트워크 전환을 늦지 않게 반영하는 최대 대기.
const MAX_POLL_SECS: u64 = 5;
/// 직접 실행은 승인 대기(5분)와 판매자 응답을 합쳐도 이 안에 끝난다. 더 오래된 표식은 끊긴 실행이다.
const MANUAL_RUN_MAX_SECS: u64 = 900;

/// 잠금 때문에 보류한 규칙. 세션이 열렸다는 표식이 바뀌면 다음 주기를 기다리지 않고 다시 돌린다.
struct HeldByLock {
    rules: BTreeSet<String>,
    seen: Option<Vec<u8>>,
}

impl HeldByLock {
    fn new(dir: &Path) -> Self {
        Self {
            rules: BTreeSet::new(),
            seen: read_worker_unlock_in(dir),
        }
    }

    fn release_if_unlocked(
        &mut self,
        dir: &Path,
        schedules: &mut BTreeMap<String, RuleSchedule>,
        now: u64,
    ) {
        let mark = read_worker_unlock_in(dir);
        if mark == self.seen {
            return;
        }
        self.seen = mark;
        for id in std::mem::take(&mut self.rules) {
            if let Some(s) = schedules.get_mut(&id) {
                s.next_due_at = s.next_due_at.min(now);
            }
        }
    }
}

/// 앞선 데몬이 서명을 보낸 뒤 끊긴 실행을 기록으로 되살린다. 데몬 잠금을 쥔 뒤에만 부른다.
fn recover_interrupted(dir: &Path) -> Vec<WorkerRunRecord> {
    let now = now_secs();
    recover_interrupted_runs_in(
        dir,
        ts!(
            "서명을 보낸 뒤 실행이 끊겼습니다. 결제됐을 수 있으니 지갑 내역을 확인하십시오.",
            "The run was cut off after the signature was sent. It may have been paid, so check wallet history."
        ),
        |s| {
            s.trigger == WorkerRunTrigger::Scheduled
                || s.started_at.saturating_add(MANUAL_RUN_MAX_SECS) < now
        },
    )
    .unwrap_or_else(|e| {
        eprintln!("[kura worker] 끊긴 실행을 확인하지 못했습니다: {e}");
        Vec::new()
    })
}

/// 실행 결과에 맞춘 다음 예정. 반복 결제로 막혔으면 차단 창만 비켜서 다시 잡는다.
fn due_after(record: &WorkerRunRecord, every_secs: u64, seed: u64) -> u64 {
    if record.detail.starts_with(HEADLESS_REPEAT_PREFIX) {
        due_after_repeat_block(record.finished_at, every_secs, seed)
    } else {
        next_due_after_run(record.finished_at, every_secs, seed)
    }
}

fn print_line(record: &WorkerRunRecord) -> Result<(), String> {
    let line = serde_json::to_string(record).map_err(|e| {
        tf!("출력을 직렬화하지 못했습니다: {e}", "Couldn't serialize the output: {e}")
    })?;
    println!("{line}");
    Ok(())
}

struct DaemonLock(File);

impl DaemonLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let file = open_lock_nofollow(dir, WORKER_DAEMON_LOCK_FILE)
            .map_err(|e| tf!("워커 잠금 파일을 열지 못했습니다: {e}", "Couldn't open the worker lock: {e}"))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(ts!(
                "워커 데몬이 이미 실행 중입니다.",
                "The worker daemon is already running."
            )
            .into()),
            Err(TryLockError::Error(e)) => Err(e.to_string()),
        }
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// 루프가 어떤 경로로 끝나도 생존 표시를 지운다.
struct AliveGuard;

impl AliveGuard {
    fn start() -> Self {
        write_alive_for(WORKER_AGENT_ID);
        Self
    }
}

impl Drop for AliveGuard {
    fn drop(&mut self) {
        clear_alive_for(WORKER_AGENT_ID);
    }
}

/// SIGINT·SIGTERM(Windows는 Ctrl+C)을 받으면 진행 중인 실행을 끝낸 뒤 멈추도록 표시한다.
fn watch_shutdown() -> (Arc<AtomicBool>, Arc<Notify>) {
    let stop = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());
    let (s, n) = (stop.clone(), notify.clone());
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            match signal(SignalKind::terminate()) {
                Ok(mut term) => {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = term.recv() => {}
                    }
                }
                Err(_) => {
                    let _ = tokio::signal::ctrl_c().await;
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        s.store(true, Ordering::SeqCst);
        n.notify_one();
    });
    (stop, notify)
}

fn seed_for(id: &str) -> u64 {
    std::hash::RandomState::new().hash_one((id, now_secs(), std::process::id()))
}

pub(super) async fn run(once: bool, json: bool) -> Result<bool, String> {
    let dir = kura_mcp::wallet::data_dir()?;
    let _lock = DaemonLock::acquire(&dir)?;
    let _alive = AliveGuard::start();
    let (stop, notify) = watch_shutdown();
    let started = now_secs();
    let mut schedules: BTreeMap<String, RuleSchedule> = BTreeMap::new();
    let mut last_warning: Option<String> = None;
    let mut once_records: Vec<WorkerRunRecord> = Vec::new();
    if !json {
        println!("{}", ts!("워커를 시작했습니다.", "Worker started."));
    }
    for record in recover_interrupted(&dir) {
        if !json {
            println!("{}", super::run_line(&record, now_secs(), lang()));
        } else if once {
            once_records.push(record);
        } else {
            print_line(&record)?;
        }
    }
    let mut held = HeldByLock::new(&dir);
    while !stop.load(Ordering::SeqCst) {
        write_alive_for(WORKER_AGENT_ID);
        let now = if once { started } else { now_secs() };
        let rules = match read_worker_rules_in(&dir) {
            Ok(file) if !file.paused => Some(file.rules),
            Ok(_) => {
                last_warning = None;
                None
            }
            Err(e) => {
                let msg = tf!(
                    "[kura worker] 규칙 파일을 읽지 못해 실행을 멈췄습니다: {e}",
                    "[kura worker] Couldn't read the rules file, so nothing runs: {e}"
                );
                if once {
                    return Err(msg);
                }
                if last_warning.as_ref() != Some(&msg) {
                    eprintln!("{msg}");
                    last_warning = Some(msg);
                }
                None
            }
        };
        let due = match &rules {
            Some(rules) => match read_worker_runs_in(&dir) {
                Ok(runs) => {
                    last_warning = None;
                    let last = runs.last_finished_by_rule();
                    let chain = active_chain().chain_id;
                    let active: Vec<_> =
                        rules.iter().filter(|r| !runs.is_halted(r)).cloned().collect();
                    sync_schedules(&mut schedules, &active, &last, now, chain, seed_for);
                    held.release_if_unlocked(&dir, &mut schedules, now);
                    next_due_rule(&schedules, now).and_then(|id| {
                        let rule = rules.iter().find(|r| r.id == id).cloned();
                        rule.map(|r| (r, chain))
                    })
                }
                Err(e) => {
                    let msg = tf!(
                        "[kura worker] 실행 기록을 읽지 못해 조기 재결제를 막고 멈췄습니다: {e}",
                        "[kura worker] Couldn't read run history, so nothing runs to avoid early re-payment: {e}"
                    );
                    if once {
                        return Err(msg);
                    }
                    if last_warning.as_ref() != Some(&msg) {
                        eprintln!("{msg}");
                        last_warning = Some(msg);
                    }
                    schedules.clear();
                    None
                }
            },
            None => {
                schedules.clear();
                None
            }
        };
        if let Some((rule, chain)) = due {
            let record = kura_mcp::worker::execute_rule_in(
                &dir,
                &rule,
                WorkerRunTrigger::Scheduled,
                true,
                false,
                chain,
            )
            .await;
            if let Some(s) = schedules.get_mut(&rule.id) {
                s.next_due_at = due_after(&record, s.every_secs, seed_for(&rule.id));
            }
            if record.status == WorkerRunStatus::PausedLocked {
                held.rules.insert(rule.id.clone());
            } else {
                held.rules.remove(&rule.id);
            }
            if json {
                if once {
                    once_records.push(record);
                } else {
                    print_line(&record)?;
                }
            } else {
                println!("{}", super::run_line(&record, now_secs(), lang()));
            }
            continue;
        }
        if once {
            break;
        }
        let wait = next_wakeup_secs(&schedules, now_secs(), MAX_POLL_SECS);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
            _ = notify.notified() => {}
        }
    }
    if json && once {
        print_json(&once_records)?;
    } else if !json {
        println!("{}", ts!("워커를 멈췄습니다.", "Worker stopped."));
    }
    Ok(true)
}
