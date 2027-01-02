// 끊긴 실행 복구·연속 불명 정지·잠금 보류의 주기 보존·반복 차단 재예약 검증.

use super::tests::{rule, run, temp_dir};
use super::*;
use crate::REPEAT_WINDOW_SECS;

fn start(run_id: &str, at: u64) -> WorkerRunStart {
    WorkerRunStart {
        run_id: run_id.into(),
        rule_id: "a".into(),
        rule_name: "n".into(),
        chain_id: crate::BASE_SEPOLIA_ID,
        trigger: WorkerRunTrigger::Scheduled,
        notify: NotifyPolicy::OnChange,
        started_at: at,
        amount_usdc: "0.01".into(),
    }
}

#[test]
fn finished_run_clears_its_sent_mark() {
    let dir = temp_dir("sent-clear");
    let mut done = run("a", WorkerRunStatus::Ok, 100, None);
    done.run_id = "one".into();
    mark_worker_run_sent_in(&dir, start("one", 90)).unwrap();
    append_worker_run_in(&dir, done).unwrap();
    assert!(read_worker_runs_in(&dir).unwrap().in_flight.is_empty());
    assert!(recover_interrupted_runs_in(&dir, "x", |_| true).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn interrupted_run_returns_as_uncertain_and_keeps_its_cycle() {
    let dir = temp_dir("sent-lost");
    mark_worker_run_sent_in(&dir, start("dead", 100)).unwrap();
    mark_worker_run_sent_in(&dir, start("alive", 110)).unwrap();
    let out = recover_interrupted_runs_in(&dir, "끊김", |s| s.run_id == "dead").unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].status, WorkerRunStatus::Uncertain);
    assert_eq!(out[0].quoted_usdc.as_deref(), Some("0.01"));
    assert!(out[0].should_notify);
    let file = read_worker_runs_in(&dir).unwrap();
    assert_eq!(file.in_flight.len(), 1);
    assert_eq!(file.runs.len(), 1);
    // 재시작 직후 바로 다시 결제하지 않는다.
    assert_eq!(file.last_finished_by_rule()["a"], 100);
    assert!(recover_interrupted_runs_in(&dir, "끊김", |s| s.run_id == "dead").unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_unsettled_runs_halt_until_success_or_edit() {
    let dir = temp_dir("halt");
    let mut r = rule("a");
    let add = |status, at, paid: Option<&str>| {
        let mut rec = run("a", status, at, None);
        rec.paid_usdc = paid.map(Into::into);
        append_worker_run_with_notify_in(&dir, Some(NotifyPolicy::ErrorOnly), rec).unwrap()
    };
    assert!(!add(WorkerRunStatus::Uncertain, 10, None).is_halted(&r));
    // 결제 없이 끝난 실행은 이어진 횟수를 지우지도 늘리지도 않는다.
    assert!(!add(WorkerRunStatus::SkippedPrice, 20, None).is_halted(&r));
    assert!(!add(WorkerRunStatus::Error, 30, None).is_halted(&r));
    // 낸 뒤 판매자가 오류를 돌려준 실행도 센다.
    let halted = add(WorkerRunStatus::Error, 40, Some("0.01"));
    assert!(halted.is_halted(&r) && halted.runs[0].should_notify);

    // 같은 초에 수정 저장해도 정지가 풀려야 한다.
    r.updated_at = 40;
    assert!(!halted.is_halted(&r), "같은 초에 다시 저장해도 풀린다");
    assert!(!halted.halts_after_rule(&r));
    r.updated_at = 2;
    assert!(halted.halts_after_rule(&r));
    // 수동 규칙은 자동 반복 정지 대상이 아니다.
    let mut manual = r.clone();
    manual.trigger = WorkerTrigger::Manual;
    assert!(!halted.halts_after_rule(&manual));
    // unsettled 초기화는 지정 규칙 또는 전체를 비운다.
    clear_worker_unsettled_in(&dir, Some("a")).unwrap();
    assert!(!read_worker_runs_in(&dir).unwrap().is_halted(&r));
    assert!(!add(WorkerRunStatus::Uncertain, 45, None).is_halted(&r), "초기화 뒤 첫 실패는 정지되지 않는다");
    assert!(add(WorkerRunStatus::Uncertain, 46, None).is_halted(&r));
    assert!(!add(WorkerRunStatus::Ok, 50, Some("0.01")).is_halted(&r), "성공하면 풀린다");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn locked_hold_does_not_spend_the_cycle() {
    let dir = temp_dir("hold");
    append_worker_run_in(&dir, run("a", WorkerRunStatus::Ok, 100, None)).unwrap();
    let file =
        append_worker_run_in(&dir, run("a", WorkerRunStatus::PausedLocked, 5_000, None)).unwrap();
    assert_eq!(file.last_finished_by_rule()["a"], 100);

    assert_eq!(read_worker_unlock_in(&dir), None);
    signal_worker_unlock_in(&dir).unwrap();
    let first = read_worker_unlock_in(&dir);
    signal_worker_unlock_in(&dir).unwrap();
    assert!(first.is_some() && first != read_worker_unlock_in(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn schedule_stays_clear_of_the_repeat_window() {
    for seed in 0..200 {
        assert!(jittered_interval_secs(MIN_INTERVAL_SECS, seed) > REPEAT_WINDOW_SECS);
        let due = due_after_repeat_block(1_000, 86_400, seed);
        assert!((1_000 + REPEAT_WINDOW_SECS + 30..1_000 + REPEAT_WINDOW_SECS + 90).contains(&due));
    }
}
