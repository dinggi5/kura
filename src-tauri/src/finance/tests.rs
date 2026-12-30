use super::*;
use std::panic::catch_unwind;
use std::sync::{mpsc, Barrier};
use std::thread;
use std::time::Duration;

const OPS: [FinanceOp; 6] = [
    ManualSend,
    ManualApproval,
    AutoApproval,
    Vault,
    WalletMutation,
    Install,
];

#[test]
fn permit_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<FinancePermit<'static>>();
}

fn race(ops: &[FinanceOp]) {
    let gate = FinanceGate::new();
    let start = Barrier::new(ops.len());
    let results = thread::scope(|scope| {
        let workers: Vec<_> = ops
            .iter()
            .map(|&op| {
                let (gate, start) = (&gate, &start);
                scope.spawn(move || {
                    start.wait();
                    gate.try_enter(op)
                })
            })
            .collect();
        // 모든 진입 시도가 끝날 때까지 성공한 작업의 허가증을 보관한다.
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    let mut winners = results.iter().flatten();
    let winner = winners.next().unwrap();
    assert!(winners.next().is_none());
    assert!(gate.is_busy());
    assert_eq!(gate.is_manual_send_active(), winner.op() == ManualSend);
    assert_eq!(gate.is_installing_or_restarting(), winner.op() == Install);
    for error in results.iter().filter_map(|result| result.as_ref().err()) {
        assert_eq!(*error, GateError::Busy(winner.op()));
    }
    drop(results);
    assert_eq!(gate.phase(), Ok(Ready));
}

#[test]
fn simultaneous_manual_sends_have_one_winner() {
    race(&[ManualSend, ManualSend]);
}

#[test]
fn all_operations_compete_for_the_same_gate() {
    race(&OPS);
}

#[test]
fn error_and_panic_release_the_permit() {
    fn fail(gate: &FinanceGate) -> Result<(), GateError> {
        let _permit = gate.try_enter(ManualApproval)?;
        Err(GateError::SessionInvalidated)
    }
    let gate = FinanceGate::new();
    assert_eq!(fail(&gate), Err(GateError::SessionInvalidated));
    assert_eq!(gate.phase(), Ok(Ready));
    assert!(catch_unwind(|| {
        let _permit = gate.try_enter(ManualSend).unwrap();
        panic!("작업 중단");
    })
    .is_err());
    assert_eq!(gate.phase(), Ok(Ready));
    assert!(!gate.is_busy());
}

#[test]
fn poisoned_state_fails_closed_even_after_drop() {
    let gate = FinanceGate::new();
    let permit = gate.try_enter(Install).unwrap();
    assert!(catch_unwind(|| {
        let _guard = gate.state.lock().unwrap();
        panic!("상태 변경 중단");
    })
    .is_err());
    assert_eq!(
        gate.validate_before_commit(&permit, false),
        Err(GateError::Poisoned)
    );
    assert_eq!(
        gate.validate_session(permit.session_epoch()),
        Err(GateError::Poisoned)
    );
    assert_eq!(gate.commit_restart(permit), Err(GateError::Poisoned));
    assert_eq!(gate.phase(), Err(GateError::Poisoned));
    assert!(gate.is_busy());
    assert!(gate.is_emergency_locked());
    assert_eq!(gate.try_enter(ManualSend).err(), Some(GateError::Poisoned));
    assert_eq!(gate.try_begin_exit(), Err(GateError::Poisoned));
    assert!(!crate::app_menu::decide_terminate(&gate));
}

#[test]
fn only_install_can_seal_the_gate_for_restart() {
    let gate = FinanceGate::new();
    for op in OPS.into_iter().filter(|&op| op != Install) {
        let permit = gate.try_enter(op).unwrap();
        assert!(gate.commit_restart(permit).is_err());
        assert_eq!(gate.phase(), Ok(Ready));
    }
    let permit = gate.try_enter(Install).unwrap();
    assert!(gate.is_installing_or_restarting());
    assert!(!gate.is_restarting());
    gate.commit_restart(permit).unwrap();
    assert!(gate.is_restarting());
    assert!(gate.is_installing_or_restarting());
    assert!(gate.is_busy());
    assert_eq!(gate.try_begin_exit(), Err(GateError::Restarting));
    for op in OPS {
        assert_eq!(gate.try_enter(op).err(), Some(GateError::Restarting));
    }
    assert_eq!(gate.phase(), Ok(Restarting));
}

#[test]
fn equal_ids_from_different_gates_are_not_interchangeable() {
    let gate = FinanceGate::new();
    let other = FinanceGate::new();
    let local = gate.try_enter(Install).unwrap();
    let foreign = other.try_enter(Install).unwrap();
    assert_eq!(local.id, foreign.id);
    assert!(gate.validate_before_commit(&foreign, false).is_err());
    assert!(gate.commit_restart(foreign).is_err());
    assert_eq!(other.phase(), Ok(Ready));
    assert_eq!(gate.validate_before_commit(&local, false), Ok(()));
    gate.commit_restart(local).unwrap();
}

#[test]
fn stale_drop_cannot_clear_newer_or_terminal_state() {
    for phase in [
        Running {
            op: Install,
            id: 99,
        },
        Restarting,
        Exiting,
    ] {
        let gate = FinanceGate::new();
        let stale = gate.try_enter(Install).unwrap();
        gate.state.lock().unwrap().phase = phase;
        assert!(gate.commit_restart(stale).is_err());
        assert_eq!(gate.phase(), Ok(phase));
    }
}

#[test]
fn exit_waits_for_no_work_and_is_permanent() {
    let gate = FinanceGate::new();
    for op in OPS {
        let permit = gate.try_enter(op).unwrap();
        assert_eq!(gate.try_begin_exit(), Err(GateError::Busy(op)));
        assert_eq!(gate.validate_before_commit(&permit, false), Ok(()));
    }
    gate.try_begin_exit().unwrap();
    gate.try_begin_exit().unwrap();
    assert_eq!(gate.phase(), Ok(Exiting));
    assert!(gate.is_busy());
    assert!(!gate.is_restarting());
    for op in OPS {
        assert_eq!(gate.try_enter(op).err(), Some(GateError::Exiting));
    }
}

#[test]
fn invalidation_does_not_wait_for_the_running_permit() {
    for emergency in [true, false] {
        let gate = FinanceGate::new();
        let start = Barrier::new(2);
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let permit = gate.try_enter(AutoApproval).unwrap();
            let session = permit.session_epoch();
            assert_eq!(gate.validate_session(session), Ok(()));
            assert_eq!(
                gate.validate_before_commit(&permit, true),
                Err(GateError::SessionInvalidated)
            );
            scope.spawn(|| {
                start.wait();
                let epoch = if emergency {
                    gate.set_emergency_locked(true)
                } else {
                    gate.bump_session_epoch()
                };
                tx.send(epoch).unwrap();
            });
            start.wait();
            let epoch = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(epoch, session + 1);
            assert_eq!(gate.session_epoch(), epoch);
            assert!(gate.is_busy());
            if emergency {
                assert!(gate.is_emergency_locked());
                assert_eq!(
                    gate.validate_session(epoch),
                    Err(GateError::EmergencyLocked)
                );
                for required in [true, false] {
                    assert_eq!(
                        gate.validate_before_commit(&permit, required),
                        Err(GateError::EmergencyLocked)
                    );
                }
                assert_eq!(gate.set_emergency_locked(false), epoch);
            }
            assert_eq!(
                gate.validate_session(session),
                Err(GateError::SessionInvalidated)
            );
            assert_eq!(gate.validate_session(epoch), Ok(()));
            assert_eq!(
                gate.validate_before_commit(&permit, true),
                Err(GateError::SessionInvalidated)
            );
            assert_eq!(gate.validate_before_commit(&permit, false), Ok(()));
        });
    }
}

#[test]
fn emergency_lock_blocks_only_payments_and_invalidates_each_time() {
    let gate = FinanceGate::new();
    let epoch = gate.set_emergency_locked(true);
    assert_eq!(gate.set_emergency_locked(true), epoch + 1);
    for op in [ManualSend, ManualApproval, AutoApproval, Vault] {
        assert_eq!(gate.try_enter(op).err(), Some(GateError::EmergencyLocked));
    }
    for op in [WalletMutation, Install] {
        let permit = gate.try_enter(op).unwrap();
        assert_eq!(gate.validate_before_commit(&permit, false), Ok(()));
    }
}

#[test]
fn wallet_change_invalidates_both_epochs_and_next_permit_sees_them() {
    let gate = FinanceGate::new();
    let permit = gate.try_enter(WalletMutation).unwrap();
    let wallet = gate.bump_wallet_epoch(&permit);
    assert_eq!(wallet, permit.wallet_epoch() + 1);
    assert_eq!(wallet, gate.wallet_epoch());
    assert_eq!(gate.session_epoch(), permit.session_epoch() + 1);
    assert_eq!(
        gate.validate_session(permit.session_epoch()),
        Err(GateError::SessionInvalidated)
    );
    for required in [false, true] {
        assert_eq!(
            gate.validate_before_commit(&permit, required),
            Err(GateError::WalletChanged)
        );
    }
    drop(permit);
    let next = gate.try_enter(ManualSend).unwrap();
    assert_eq!(next.wallet_epoch(), wallet);
    assert_eq!(next.session_epoch(), gate.session_epoch());
    assert_eq!(gate.validate_before_commit(&next, false), Ok(()));
}

#[test]
fn missing_app_lock_blocks_every_operation() {
    assert!(FINANCE_GATE.app_lock_ok);
    let gate = FinanceGate::new_for_test(false);
    for op in OPS {
        assert_eq!(gate.try_enter(op).err(), Some(GateError::AppLockMissing));
    }
    assert_eq!(gate.phase(), Ok(Ready));
    assert!(!GateError::AppLockMissing.user_message().is_empty());
}

#[test]
fn quarantine_and_recovery_do_not_resurrect_permits() {
    let gate = FinanceGate::new();
    for op in [AutoApproval, ManualApproval, ManualSend, Vault] {
        let permit = gate.try_enter(op).unwrap();
        let epoch = gate.policy_epoch();
        gate.set_seal_blocked(true);
        assert!(gate.policy_epoch() > epoch);
        assert!(gate.session_epoch() > permit.session_epoch());
        assert_eq!(
            gate.validate_before_commit(&permit, false),
            Err(GateError::SealBlocked)
        );
        gate.set_seal_blocked(false);
        assert_eq!(
            gate.validate_before_commit(&permit, false),
            Err(GateError::SealBlocked)
        );
    }
    gate.set_seal_blocked(true);
    assert_eq!(
        gate.try_enter(AutoApproval).err(),
        Some(GateError::SealBlocked)
    );
    assert!(gate.try_enter(WalletMutation).is_ok());
}

#[test]
fn test_dir_isolates_seal_blocked_and_cache_clears_across_threads() {
    let _serial = TEST_GATE.blocking_lock();
    let dir_a = crate::store::test_dir::use_temp("iso-a");
    crate::wallet::fixture_wallet();
    let path_a = dir_a.0.join("spend.json");
    let owner = crate::wallet::identity::current_root_owner().unwrap();
    let anchor_auth = crate::seal::anchor::checkpoint_auth();
    let commit_a = match anchor_auth {
        crate::seal::anchor::AnchorAuth::Signed { commit, .. } => commit,
        _ => panic!("봉인된 테스트 지갑의 서명 기준을 읽지 못했습니다"),
    };
    crate::integrity::commit(
        &path_a,
        b"alpha",
        || {
            std::fs::write(&path_a, b"alpha")
                .map_err(|e| crate::integrity::WriteErr::NotWritten(e.to_string()))
        },
        |e| e,
    )
    .unwrap();
    let epoch_a = FINANCE_GATE.policy_epoch();
    let session_a = FINANCE_GATE.session_epoch();
    assert!(!FINANCE_GATE.seal_blocked());

    let ready = Barrier::new(2);
    let done = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            let _dir_b = crate::store::test_dir::use_temp("iso-b");
            FINANCE_GATE.set_seal_blocked(true);
            assert!(FINANCE_GATE.seal_blocked());
            crate::secure_store::set_failing(true);
            crate::secure_store::set_failing(false);
            ready.wait();
            done.wait();
        });
        ready.wait();
        assert!(!FINANCE_GATE.seal_blocked());
        assert_eq!(FINANCE_GATE.policy_epoch(), epoch_a);
        assert_eq!(FINANCE_GATE.session_epoch(), session_a);
        // B 스레드의 set_failing(캐시 초기화)은 A 폴더의 integrity·checkpoint_key·seal::anchor 캐시를 비우지 않는다.
        crate::secure_store::set_failing_keep_cache(true);
        assert!(matches!(
            crate::seal::anchor::checkpoint_auth(),
            crate::seal::anchor::AnchorAuth::Signed { commit, .. } if commit == commit_a
        ));
        assert_eq!(
            crate::integrity::check(&path_a, Some(b"alpha")).unwrap(),
            crate::integrity::Check::Verified
        );
        assert!(matches!(
            crate::checkpoint_key::load_verified(&owner, &commit_a).unwrap(),
            crate::checkpoint_key::KeyState::Valid(_)
        ));
        crate::secure_store::set_failing_keep_cache(false);
        done.wait();
    });
    assert!(!FINANCE_GATE.seal_blocked());
    assert_eq!(FINANCE_GATE.policy_epoch(), epoch_a);
}
