// 워커 규칙 저장·무결성 fail-closed·무인 결제 관문·키 연동·1회 실행 브리지 테스트.

use super::bridge::{self, parse_record, prepare_once, run_child, OnceGuard};
use super::process::{ExitInfo, ProcessHandle, ProcessSpawner};
use super::storage::{self, RulesIntegrity};
use super::{commands, status, verify_rules_for_headless, WorkerRuleInput};
use crate::policy::worker::{
    append_worker_run_in, mark_worker_run_sent_in, open_lock_nofollow, read_worker_runs_in,
    NotifyPolicy, WorkerHttpMethod, WorkerRunRecord, WorkerRunStart, WorkerRunStatus,
    WorkerRunTrigger, WorkerTarget, WorkerTrigger, WORKER_DAEMON_LOCK_FILE,
};
use crate::policy::{BASE_MAINNET_ID, WORKER_AGENT_ID};
use crate::store::test_dir;
use std::io::{self, Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 1회 실행 슬롯은 프로세스 전역이라 이 파일의 실행 테스트끼리 직렬화한다.
static ONCE_SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> (
    tokio::sync::MutexGuard<'static, ()>,
    std::sync::MutexGuard<'static, ()>,
) {
    (
        crate::finance::TEST_GATE.blocking_lock(),
        ONCE_SERIAL.lock().unwrap_or_else(|e| e.into_inner()),
    )
}

fn wallet(tag: &str) -> test_dir::Guard {
    let dir = test_dir::use_temp(tag);
    crate::wallet::fixture_wallet();
    dir
}

fn input(name: &str) -> WorkerRuleInput {
    WorkerRuleInput {
        id: None,
        name: name.into(),
        enabled: true,
        chain_id: None,
        trigger: WorkerTrigger::Interval { every_secs: 600 },
        target: WorkerTarget::Url {
            url: "https://api.example.com/report".into(),
            method: WorkerHttpMethod::Get,
            body: None,
        },
        max_price_usdc: "0.05".into(),
        notify: NotifyPolicy::OnChange,
        memo: None,
    }
}

fn rules_file(dir: &test_dir::Guard) -> std::path::PathBuf {
    dir.0.join("worker_rules.json")
}

fn verified_rules() -> Vec<crate::policy::worker::WorkerRule> {
    match storage::load_verified_rules() {
        RulesIntegrity::Verified(f) => f.rules,
        other => panic!("검증된 규칙이 아니다: {other:?}"),
    }
}

#[test]
fn fresh_store_passes_headless_and_shows_no_rules() {
    let _s = serial();
    let _dir = wallet("worker-fresh");
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Fresh);
    assert!(verify_rules_for_headless().is_ok());
    let view = status::rules_view();
    assert!(view.integrity_ok && view.rules.is_empty());
}

#[test]
fn save_issues_key_and_anchors_file_with_unique_ids() {
    let _s = serial();
    let _dir = wallet("worker-save");
    let first = commands::save_rule(input("Price Watch"), Some("pw".into())).unwrap();
    assert_eq!(first.id, "price-watch");
    assert!(bridge::worker_key_ready());
    // 이미 등록된 키는 비밀번호 없이 그대로 쓴다.
    let second = commands::save_rule(input("Price Watch"), None).unwrap();
    assert_eq!(second.id, "price-watch-2");
    let korean = commands::save_rule(input("가격 감시"), None).unwrap();
    assert_eq!(korean.id, "rule");
    assert_eq!(verified_rules().len(), 3);
    let mut edit = input("Renamed");
    edit.id = Some(first.id.clone());
    let edited = commands::save_rule(edit, None).unwrap();
    assert_eq!(
        (edited.name.as_str(), edited.created_at),
        ("Renamed", first.created_at)
    );
    assert_eq!(verified_rules().len(), 3);
}

#[test]
fn locked_session_without_password_writes_nothing() {
    let _s = serial();
    let dir = wallet("worker-locked");
    let err = commands::save_rule(input("Feed"), None).unwrap_err();
    assert_eq!(err, crate::seal::NEEDS_UNLOCK);
    assert!(!rules_file(&dir).exists());
    assert!(!bridge::worker_key_ready());
}

#[test]
fn disabling_an_existing_rule_needs_no_key() {
    let _s = serial();
    let _dir = wallet("worker-disable");
    let rule = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    crate::agents::keys::revoke(WORKER_AGENT_ID, Some("pw".into())).unwrap();
    let mut off = input("Feed");
    off.id = Some(rule.id);
    off.enabled = false;
    assert!(!commands::save_rule(off, None).unwrap().enabled);
    // 다시 켜려면 키가 필요하다.
    let mut on = input("Feed");
    on.id = Some("feed".into());
    assert_eq!(
        commands::save_rule(on, None).unwrap_err(),
        crate::seal::NEEDS_UNLOCK
    );
}

#[test]
fn external_edit_stops_everything_until_reset() {
    let _s = serial();
    let dir = wallet("worker-tamper");
    let rule = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    let path = rules_file(&dir);
    let raw = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, raw.replace("0.05", "5")).unwrap();
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Tampered);
    assert!(verify_rules_for_headless().is_err());
    assert!(commands::save_rule(input("Other"), None).is_err());
    assert!(storage::set_paused(true).is_err());
    assert!(prepare_once(&rule.id, true, None).is_err());
    assert!(prepare_once(&rule.id, false, None).is_err());
    let view = status::status_view(Default::default());
    assert!(!view.integrity_ok && view.integrity_error.is_some());
    assert_eq!(view.total_rules, 0);
    storage::reset_rules().unwrap();
    assert!(verified_rules().is_empty());
    assert!(verify_rules_for_headless().is_ok());
    let aside = std::fs::read_dir(&dir.0)
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("worker_rules.json.broken.")
        });
    assert!(aside, "변조 파일을 옆으로 치워야 한다");
}

#[test]
fn file_without_anchor_is_an_injection() {
    let _s = serial();
    let dir = wallet("worker-inject");
    std::fs::write(rules_file(&dir), br#"{"v":1,"paused":false,"rules":[]}"#).unwrap();
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Tampered);
    assert!(verify_rules_for_headless().is_err());
}

#[test]
fn deleting_the_last_rule_keeps_the_anchor() {
    let _s = serial();
    let dir = wallet("worker-delete");
    let rule = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    assert_eq!(storage::delete_rule(&rule.id).unwrap(), (true, 0));
    assert_eq!(storage::delete_rule(&rule.id).unwrap(), (false, 0));
    assert!(rules_file(&dir).exists());
    assert!(verified_rules().is_empty());
    // 기준점이 남아 있으므로 지운 뒤 주입한 파일도 잡힌다.
    std::fs::remove_file(rules_file(&dir)).unwrap();
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Tampered);
}

#[cfg(unix)]
#[test]
fn links_and_oversized_files_are_tampered() {
    let _s = serial();
    let dir = wallet("worker-links");
    let real = dir.0.join("elsewhere.json");
    std::fs::write(&real, br#"{"v":1,"rules":[]}"#).unwrap();
    std::os::unix::fs::symlink(&real, rules_file(&dir)).unwrap();
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Tampered);
    assert!(storage::reset_rules().is_err(), "링크는 옮기지 않는다");
    std::fs::remove_file(rules_file(&dir)).unwrap();
    let big = vec![b' '; crate::policy::worker::WORKER_RULES_MAX_BYTES + 1];
    std::fs::write(rules_file(&dir), big).unwrap();
    assert_eq!(storage::load_verified_rules(), RulesIntegrity::Tampered);
}

#[test]
fn pause_blocks_headless_payments() {
    let _s = serial();
    let _dir = wallet("worker-pause");
    commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    assert!(storage::set_paused(true).unwrap());
    assert!(verify_rules_for_headless().is_err());
    assert!(!storage::set_paused(false).unwrap());
    assert!(verify_rules_for_headless().is_ok());
}

#[test]
fn service_targets_must_exist_on_the_same_network() {
    let _s = serial();
    let _dir = wallet("worker-service");
    let service = |id: &str, method, body| WorkerTarget::Service {
        service_id: id.into(),
        method,
        body,
    };
    let mut missing = input("Missing");
    missing.target = service("no-such-service", None, None);
    assert!(commands::save_rule(missing, Some("pw".into())).is_err());
    let mut wrong_net = input("Exa");
    wrong_net.chain_id = Some(crate::policy::BASE_SEPOLIA_ID);
    wrong_net.target = service("exa-search", None, None);
    assert!(commands::save_rule(wrong_net, Some("pw".into())).is_err());
    let mut ok = input("Exa");
    ok.chain_id = Some(BASE_MAINNET_ID);
    let body = serde_json::json!({ "query": "x402" });
    ok.target = service("exa-search", Some(WorkerHttpMethod::Post), Some(body));
    assert_eq!(
        commands::save_rule(ok, Some("pw".into())).unwrap().chain_id,
        BASE_MAINNET_ID
    );
    // 다른 네트워크 규칙은 실행하지 않는다.
    assert!(prepare_once("exa", false, None).is_err());
}

#[test]
fn deleting_the_last_rule_revokes_the_key_only_without_a_mandate() {
    let _s = serial();
    let _dir = wallet("worker-revoke");
    let rule = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    // 명시적 `revoke_key: Some(false)`는 위임장이 없어도 키를 유지한다.
    assert!(commands::delete_rule(&rule.id, Some(false), Some("pw".into())).unwrap());
    assert!(bridge::worker_key_ready());

    let rule = commands::save_rule(input("Feed"), None).unwrap();
    assert!(commands::delete_rule(&rule.id, None, Some("pw".into())).unwrap());
    assert!(!bridge::worker_key_ready());
    assert!(crate::agents::registered_address(WORKER_AGENT_ID).is_none());

    let rule = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    crate::agents::view::set_mandate(
        WORKER_AGENT_ID.into(),
        Some("pw".into()),
        "10".into(),
        "5".into(),
        vec!["https://api.example.com".into()],
        30,
        false,
        None,
    )
    .unwrap();
    assert!(status::status_view(Default::default()).mandate.is_some());
    assert!(commands::delete_rule(&rule.id, None, Some("pw".into())).unwrap());
    assert!(bridge::worker_key_ready(), "위임장이 있으면 키를 남긴다");
    // 규칙이 비어 있을 때 존재하지 않는 ID 삭제 요청이 워커 키를 지우면 안 된다.
    assert!(!commands::delete_rule("nope", Some(true), Some("pw".into())).unwrap());
    assert!(bridge::worker_key_ready());

    // `revoke_key: Some(true)`에 비밀번호가 없으면 규칙을 지우지 않고 NEEDS_UNLOCK을 돌려주며, 재시도로 함께 정리한다.
    let rule = commands::save_rule(input("Feed"), None).unwrap();
    assert_eq!(
        commands::delete_rule(&rule.id, Some(true), None).unwrap_err(),
        crate::seal::NEEDS_UNLOCK
    );
    assert_eq!(verified_rules().len(), 1);
    assert!(commands::delete_rule(&rule.id, Some(true), Some("pw".into())).unwrap());
    assert!(!bridge::worker_key_ready());
    assert!(verified_rules().is_empty());
}

#[test]
fn run_history_filters_by_rule_and_limit() {
    let _s = serial();
    let dir = wallet("worker-runs");
    for (i, id) in ["a", "b", "a"].iter().enumerate() {
        append_worker_run_in(&dir.0, record(id, WorkerRunStatus::Ok, i as u64)).unwrap();
    }
    let runs = storage::read_runs(Some("a"), None).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].finished_at, 2, "최신순");
    assert_eq!(storage::read_runs(None, Some(1)).unwrap().len(), 1);
}

fn record(rule_id: &str, status: WorkerRunStatus, at: u64) -> WorkerRunRecord {
    WorkerRunRecord {
        run_id: format!("run-{at}"),
        rule_id: rule_id.into(),
        rule_name: "Feed".into(),
        chain_id: crate::chain::active_chain().chain_id,
        trigger: WorkerRunTrigger::Manual,
        started_at: at,
        finished_at: at,
        status,
        http_status: None,
        paid_usdc: Some("0.01".into()),
        quoted_usdc: None,
        settlement_tx: None,
        body_sha256: None,
        changed: false,
        should_notify: true,
        summary: "Paid 0.01 USDC".into(),
        detail: String::new(),
    }
}

#[test]
fn notice_hides_amounts_when_asked() {
    let r = record("feed", WorkerRunStatus::Ok, 1);
    let (title, body) = status::run_notice(&r, false);
    assert!(title.contains("Feed") && body.contains("0.01"));
    let (title, body) = status::run_notice(&r, true);
    assert!(title.contains("Feed"));
    assert!(!body.contains("0.01") && !body.contains("USDC"));
}

/// 미리 정한 출력을 내고 지정한 때 끝나는 모의 1회 실행 프로세스.
struct Scripted {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<i32>,
    args: Arc<Mutex<Vec<String>>>,
    terminated: Arc<AtomicBool>,
}

struct ScriptedChild {
    stdout: Option<Vec<u8>>,
    stderr: Option<Vec<u8>>,
    exit: Option<i32>,
    terminated: Arc<AtomicBool>,
}

impl ProcessSpawner for Scripted {
    fn spawn(&self, args: &[&str]) -> io::Result<Box<dyn ProcessHandle>> {
        *self.args.lock().unwrap() = args.iter().map(|s| s.to_string()).collect();
        Ok(Box::new(ScriptedChild {
            stdout: Some(self.stdout.clone()),
            stderr: Some(self.stderr.clone()),
            exit: self.exit,
            terminated: self.terminated.clone(),
        }))
    }
}

impl ProcessHandle for ScriptedChild {
    fn pid(&self) -> u32 {
        4242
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
        Ok(match self.exit {
            Some(code) => Some(ExitInfo { code: Some(code) }),
            None if self.terminated.load(Ordering::SeqCst) => Some(ExitInfo { code: None }),
            None => None,
        })
    }
    fn terminate(&mut self, _grace: Duration) {
        self.terminated.store(true, Ordering::SeqCst);
    }
}

fn scripted(stdout: &[u8], stderr: &[u8], exit: Option<i32>) -> Scripted {
    Scripted {
        stdout: stdout.to_vec(),
        stderr: stderr.to_vec(),
        exit,
        args: Arc::default(),
        terminated: Arc::default(),
    }
}

#[test]
fn run_reads_the_record_even_with_a_failing_exit_code() {
    let _s = serial();
    let _dir = test_dir::use_temp("worker-once-record");
    let json =
        serde_json::to_vec_pretty(&record("feed", WorkerRunStatus::SkippedPrice, 5)).unwrap();
    let spawner = scripted(&json, b"", Some(1));
    let got = run_child(&spawner, "feed", true, true, Duration::from_secs(5)).unwrap();
    assert_eq!(got.status, WorkerRunStatus::SkippedPrice);
    assert_eq!(
        *spawner.args.lock().unwrap(),
        ["worker", "run", "feed", "--json", "--headless", "--fresh"]
    );
    // 다른 규칙의 기록이나 깨진 출력은 받지 않고 stderr 사유를 붙인다.
    let other = scripted(&json, b"", Some(0));
    assert!(run_child(&other, "other", false, false, Duration::from_secs(5)).is_err());
    let broken = scripted(b"not json", b"warn\nfatal: boom\n", Some(2));
    let err = run_child(&broken, "feed", false, false, Duration::from_secs(5)).unwrap_err();
    assert!(err.ends_with("fatal: boom"), "{err}");
    assert!(parse_record(b"  \n", "feed").is_none());
}

#[test]
fn run_times_out_and_kills_the_child() {
    let _s = serial();
    let _dir = test_dir::use_temp("worker-once-timeout");
    let spawner = scripted(b"", b"", None);
    let err = run_child(&spawner, "feed", true, false, Duration::from_millis(100)).unwrap_err();
    assert!(!err.is_empty());
    assert!(spawner.terminated.load(Ordering::SeqCst));
}

#[test]
fn cancel_stops_a_running_child_and_waits_for_it() {
    let _s = serial();
    let spawner = Arc::new(scripted(b"", b"", None));
    let slot = OnceGuard::acquire().unwrap();
    assert!(OnceGuard::acquire().is_err(), "동시 실행은 막는다");
    let s2 = spawner.clone();
    let run = std::thread::spawn(move || {
        run_child(s2.as_ref(), "feed", false, false, Duration::from_secs(30))
    });
    // 자식이 등록된 뒤 끊는다.
    let started = std::time::Instant::now();
    while spawner.args.lock().unwrap().is_empty() && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    bridge::cancel_once();
    bridge::wait_once(std::time::Instant::now() + Duration::from_secs(3));
    assert!(spawner.terminated.load(Ordering::SeqCst));
    assert!(run.join().unwrap().is_err());
    // 이미 중단 요청을 받은 슬롯에서는 새 자식을 띄우지 않는다.
    let fresh = scripted(b"", b"", Some(0));
    assert!(run_child(&fresh, "feed", false, false, Duration::from_secs(1)).is_err());
    assert!(fresh.args.lock().unwrap().is_empty());
    drop(slot);
    assert!(!bridge::once_active());
}

#[test]
fn prepare_rejects_missing_and_unknown_rules() {
    let _s = serial();
    let _dir = wallet("worker-prepare");
    assert!(prepare_once("feed", false, None).is_err(), "규칙 파일이 없다");
    assert!(prepare_once("Bad ID", false, None).is_err());
    commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    assert!(prepare_once("nope", false, None).is_err());
    assert_eq!(prepare_once("feed", false, None).unwrap().id, "feed");
    // 일시정지 중에는 무인 1회 실행을 스폰 전에 막고, 수동 실행은 허용한다.
    storage::set_paused(true).unwrap();
    assert!(prepare_once("feed", true, None).is_err());
    assert_eq!(prepare_once("feed", false, None).unwrap().id, "feed");
    storage::set_paused(false).unwrap();
    crate::finance::FINANCE_GATE.set_emergency_locked(true);
    assert!(prepare_once("feed", false, None).is_err());
    crate::finance::FINANCE_GATE.set_emergency_locked(false);
}

#[test]
fn once_hold_blocks_new_runs_even_after_active_slot_drops() {
    let _s = serial();
    let slot = OnceGuard::acquire().unwrap();
    bridge::hold_once();
    drop(slot);
    assert!(OnceGuard::acquire().is_err(), "보류가 남아 있으면 새 실행을 막는다");
    bridge::release_once_hold();
    let _reopened = OnceGuard::acquire().unwrap();
}

#[test]
fn autopay_ready_requires_all_four_nonzero_caps() {
    let _s = serial();
    let _dir = wallet("worker-autopay-ready");
    let chain = crate::chain::active_chain().chain_id;
    let mut s = crate::settings::get_settings();
    s.single_usdc = "5".into();
    s.daily_usdc = "20".into();
    s.auto_approve_usdc = "1".into();
    s.auto_daily_usdc = "5".into();
    crate::settings::set_settings(s.clone(), Some("pw".into())).unwrap();
    assert!(!crate::session::is_autopay_ready(chain));
    crate::session::unlock_for_test().unwrap();
    assert!(crate::session::is_autopay_ready(chain));
    // 다른 체인은 한도가 설정되지 않아 false여야 한다.
    assert!(!crate::session::is_autopay_ready(BASE_MAINNET_ID));
    // 자율 한도를 끄면 false로 내려간다.
    s.auto_approve_usdc = "0".into();
    s.auto_daily_usdc = "0".into();
    crate::settings::set_settings(s, Some("pw".into())).unwrap();
    crate::session::unlock_for_test().unwrap();
    assert!(!crate::session::is_autopay_ready(chain));
    crate::session::clear();
}

#[test]
fn status_counts_active_interval_rules_on_this_network() {
    let _s = serial();
    let _dir = wallet("worker-status");
    commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    let mut manual = input("Manual");
    manual.trigger = WorkerTrigger::Manual;
    commands::save_rule(manual, None).unwrap();
    let view = status::status_view(Default::default());
    assert_eq!((view.total_rules, view.active_rules), (2, 1));
    assert!(view.key_registered && view.key_file);
    assert_eq!(view.state, "stopped");
    assert!(view.next_due_at.is_some());
}

fn sent(id: &str, trigger: WorkerRunTrigger) -> WorkerRunStart {
    WorkerRunStart {
        run_id: format!("run-{id}"),
        rule_id: id.into(),
        rule_name: id.into(),
        chain_id: crate::policy::BASE_SEPOLIA_ID,
        trigger,
        notify: NotifyPolicy::OnChange,
        started_at: crate::store::now_secs() + 1,
        amount_usdc: "0.01".into(),
    }
}

#[test]
fn killed_run_after_signing_returns_an_uncertain_record() {
    let _s = serial();
    let dir = test_dir::use_temp("worker-once-cut");
    mark_worker_run_sent_in(&dir.0, sent("feed", WorkerRunTrigger::Manual)).unwrap();
    mark_worker_run_sent_in(&dir.0, sent("other", WorkerRunTrigger::Manual)).unwrap();
    let spawner = scripted(b"", b"", None);
    let got = run_child(&spawner, "feed", false, false, Duration::from_millis(100)).unwrap();
    assert_eq!(got.status, WorkerRunStatus::Uncertain);
    assert_eq!(got.quoted_usdc.as_deref(), Some("0.01"));
    let left = read_worker_runs_in(&dir.0).unwrap().in_flight;
    assert_eq!(left.len(), 1, "다른 규칙의 실행은 건드리지 않는다");
}

#[test]
fn stopped_daemon_runs_are_recovered_only_without_a_live_daemon() {
    let _s = serial();
    let dir = test_dir::use_temp("worker-daemon-cut");
    mark_worker_run_sent_in(&dir.0, sent("feed", WorkerRunTrigger::Scheduled)).unwrap();
    let lock = open_lock_nofollow(&dir.0, WORKER_DAEMON_LOCK_FILE).unwrap();
    lock.try_lock().unwrap();
    assert!(storage::recover_scheduled().is_empty());
    lock.unlock().unwrap();
    assert_eq!(storage::recover_scheduled().len(), 1);
    assert!(storage::recover_scheduled().is_empty());
}

#[test]
fn status_lists_halted_rules_until_they_are_saved_again() {
    let _s = serial();
    let dir = wallet("worker-halted");
    let saved = commands::save_rule(input("Feed"), Some("pw".into())).unwrap();
    let mut other_net = input("MainnetFeed");
    other_net.chain_id = Some(BASE_MAINNET_ID);
    let saved_other = commands::save_rule(other_net, None).unwrap();
    for at in 1..=2 {
        append_worker_run_in(&dir.0, record(&saved.id, WorkerRunStatus::Uncertain, saved.updated_at + at)).unwrap();
        append_worker_run_in(&dir.0, record(&saved_other.id, WorkerRunStatus::Uncertain, saved_other.updated_at + at)).unwrap();
    }
    // 다른 네트워크의 정지 규칙은 현재 네트워크 상태에 섞이지 않는다.
    let view = status::status_view(Default::default());
    assert_eq!(view.halted_rules, std::slice::from_ref(&saved.id));
    assert_eq!((view.active_rules, view.next_due_at), (0, None));

    // 규칙을 비활성화하면 halted_rules 에서 빠진다.
    let mut off = input("Feed");
    off.id = Some(saved.id.clone());
    off.enabled = false;
    commands::save_rule(off, None).unwrap();
    assert!(status::status_view(Default::default()).halted_rules.is_empty());

    // 다시 켜서 저장하면 연속 불명 카운터도 초기화되어 첫 1회 실패로는 정지되지 않는다.
    let mut on = input("Feed");
    on.id = Some(saved.id.clone());
    let reenabled = commands::save_rule(on, None).unwrap();
    append_worker_run_in(&dir.0, record(&reenabled.id, WorkerRunStatus::Uncertain, reenabled.updated_at + 1)).unwrap();
    assert!(status::status_view(Default::default()).halted_rules.is_empty());
    append_worker_run_in(&dir.0, record(&reenabled.id, WorkerRunStatus::Uncertain, reenabled.updated_at + 2)).unwrap();
    assert_eq!(status::status_view(Default::default()).halted_rules, [reenabled.id]);
}
