use self::FinanceOp::*;
use self::GatePhase::*;
use crate::i18n::ts;
use std::sync::{Mutex, MutexGuard};

pub(crate) static FINANCE_GATE: FinanceGate = FinanceGate::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinanceOp {
    ManualSend,
    ManualApproval,
    AutoApproval,
    WalletMutation,
    Install,
    Vault,
}

impl FinanceOp {
    fn requires_unlocked(self) -> bool {
        matches!(self, ManualSend | ManualApproval | AutoApproval | Vault)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GatePhase {
    Ready,
    Running { op: FinanceOp, id: u64 },
    Restarting,
    Exiting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GateError {
    Busy(FinanceOp),
    Restarting,
    Exiting,
    AppLockMissing,
    EmergencyLocked,
    SealBlocked,
    SessionInvalidated,
    WalletChanged,
    Poisoned,
}

impl GateError {
    pub(crate) fn user_message(&self) -> String {
        use GateError::*;
        match self {
            Busy(_) => ts!("다른 작업을 처리 중입니다.", "Another task is in progress."),
            Restarting => ts!("Kura를 다시 시작하고 있습니다.", "Kura is restarting."),
            Exiting => ts!("Kura를 종료하고 있습니다.", "Kura is closing."),
            AppLockMissing => ts!("지갑 폴더 잠금에 실패했습니다.", "Wallet folder lock failed."),
            EmergencyLocked => ts!("긴급 잠금 상태입니다.", "Emergency lock is on."),
            SealBlocked => "SEAL_BLOCKED",
            SessionInvalidated => ts!("세션이 만료되었습니다.", "Your session has expired."),
            WalletChanged => ts!("지갑이 바뀌었습니다.", "The wallet has changed."),
            Poisoned => ts!("Kura를 다시 시작해 주십시오.", "Please restart Kura."),
        }
        .into()
    }
}

#[derive(Default, Clone, Copy)]
struct SealSlot {
    seal_blocked: bool,
    policy_epoch: u64,
    session_epoch: u64,
}

struct GateState {
    phase: GatePhase,
    next_id: u64,
    wallet_epoch: u64,
    emergency_locked: bool,
    seal: SealSlot,
    #[cfg(test)]
    dir_seals: Option<std::collections::HashMap<std::path::PathBuf, SealSlot>>,
}

impl GateState {
    fn seal(&self) -> SealSlot {
        #[cfg(test)]
        if let Some(dir) = crate::store::test_dir::get() {
            return self
                .dir_seals
                .as_ref()
                .and_then(|m| m.get(&dir))
                .copied()
                .unwrap_or_default();
        }
        self.seal
    }

    fn seal_mut(&mut self) -> &mut SealSlot {
        #[cfg(test)]
        if let Some(dir) = crate::store::test_dir::get() {
            return self
                .dir_seals
                .get_or_insert_with(Default::default)
                .entry(dir)
                .or_default();
        }
        &mut self.seal
    }
}

pub(crate) struct FinanceGate {
    state: Mutex<GateState>,
    #[cfg(test)]
    app_lock_ok: bool,
}

// 작업 중에는 허가증만 보유한다. 긴급 잠금과 세션 무효화가 입출력을 기다리면 안 된다.
#[must_use]
pub(crate) struct FinancePermit<'a> {
    gate: &'a FinanceGate,
    id: u64,
    op: FinanceOp,
    wallet_epoch: u64,
    session_epoch: u64,
    policy_epoch: u64,
    armed: bool,
}

impl FinancePermit<'_> {
    pub(crate) fn op(&self) -> FinanceOp {
        self.op
    }
    pub(crate) fn wallet_epoch(&self) -> u64 {
        self.wallet_epoch
    }
    pub(crate) fn session_epoch(&self) -> u64 {
        self.session_epoch
    }

    fn active_in(&self, gate: &FinanceGate, phase: GatePhase) -> bool {
        std::ptr::eq(self.gate, gate)
            && matches!(phase, Running { id, op } if id == self.id && op == self.op)
    }
}

impl Drop for FinancePermit<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self.gate.state_for_update();
            if self.active_in(self.gate, state.phase) {
                state.phase = Ready;
            }
        }
    }
}

pub(crate) fn wallet_mutation() -> Result<FinancePermit<'static>, String> {
    FINANCE_GATE
        .try_enter(WalletMutation)
        .map_err(|e| e.user_message())
}

impl FinanceGate {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(GateState {
                phase: Ready,
                next_id: 1,
                wallet_epoch: 0,
                emergency_locked: false,
                seal: SealSlot {
                    seal_blocked: false,
                    policy_epoch: 0,
                    session_epoch: 0,
                },
                #[cfg(test)]
                dir_seals: None,
            }),
            #[cfg(test)]
            app_lock_ok: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(app_lock_ok: bool) -> Self {
        Self {
            app_lock_ok,
            ..Self::new()
        }
    }

    fn checked(&self) -> Result<MutexGuard<'_, GateState>, GateError> {
        self.state.lock().map_err(|_| GateError::Poisoned)
    }

    // 정리와 무효화는 계속하되, 이후 진입과 검증은 계속 차단한다.
    fn state_for_update(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn try_enter(&self, op: FinanceOp) -> Result<FinancePermit<'_>, GateError> {
        #[cfg(not(test))]
        let app_lock_ok = crate::app_lock::app_lock_held();
        #[cfg(test)]
        let app_lock_ok = self.app_lock_ok;
        let mut state = self.checked()?;
        match state.phase {
            Running { op, .. } => return Err(GateError::Busy(op)),
            Restarting => return Err(GateError::Restarting),
            Exiting => return Err(GateError::Exiting),
            Ready => {}
        }
        if !app_lock_ok {
            return Err(GateError::AppLockMissing);
        }
        if state.emergency_locked && op.requires_unlocked() {
            return Err(GateError::EmergencyLocked);
        }
        let seal = state.seal();
        if seal.seal_blocked && op == AutoApproval {
            return Err(GateError::SealBlocked);
        }
        let id = state.next_id;
        state.next_id = id.wrapping_add(1);
        state.phase = Running { op, id };
        Ok(FinancePermit {
            gate: self,
            id,
            op,
            wallet_epoch: state.wallet_epoch,
            session_epoch: seal.session_epoch,
            policy_epoch: seal.policy_epoch,
            armed: true,
        })
    }

    pub(crate) fn commit_restart(&self, mut permit: FinancePermit<'_>) -> Result<(), GateError> {
        let mut state = self.checked()?;
        if permit.op() != Install || !permit.active_in(self, state.phase) {
            return Err(GateError::Busy(permit.op));
        }
        state.phase = Restarting;
        permit.armed = false;
        Ok(())
    }

    pub(crate) fn try_begin_exit(&self) -> Result<(), GateError> {
        let mut state = self.checked()?;
        match state.phase {
            Running { op, .. } => return Err(GateError::Busy(op)),
            Restarting => return Err(GateError::Restarting),
            Ready | Exiting => state.phase = Exiting,
        }
        Ok(())
    }

    pub(crate) fn phase(&self) -> Result<GatePhase, GateError> {
        Ok(self.checked()?.phase)
    }
    pub(crate) fn is_busy(&self) -> bool {
        self.phase() != Ok(Ready)
    }
    pub(crate) fn is_manual_send_active(&self) -> bool {
        matches!(self.phase(), Ok(Running { op: ManualSend, .. }))
    }
    pub(crate) fn is_installing_or_restarting(&self) -> bool {
        matches!(self.phase(), Ok(Running { op: Install, .. } | Restarting))
    }
    pub(crate) fn is_restarting(&self) -> bool {
        self.phase() == Ok(Restarting)
    }

    pub(crate) fn policy_epoch(&self) -> u64 {
        self.state_for_update().seal().policy_epoch
    }

    pub(crate) fn seal_blocked(&self) -> bool {
        self.checked().map_or(true, |s| s.seal().seal_blocked)
    }

    pub(crate) fn set_seal_blocked(&self, blocked: bool) {
        let mut state = self.state_for_update();
        let slot = state.seal_mut();
        slot.seal_blocked = blocked;
        slot.policy_epoch = slot.policy_epoch.wrapping_add(1);
        if blocked {
            slot.session_epoch = slot.session_epoch.wrapping_add(1);
        }
    }

    /// 테스트 폴더 정리 시 해당 폴더에 묶인 봉인 격리 상태만 제거한다.
    #[cfg(test)]
    pub(crate) fn clear_test_dir(&self, dir: &std::path::Path) {
        let mut state = self.state_for_update();
        if let Some(map) = state.dir_seals.as_mut() {
            map.remove(dir);
        }
    }

    pub(crate) fn set_emergency_locked(&self, locked: bool) -> u64 {
        let mut state = self.state_for_update();
        state.emergency_locked = locked;
        if locked {
            let slot = state.seal_mut();
            slot.session_epoch = slot.session_epoch.wrapping_add(1);
            slot.session_epoch
        } else {
            state.seal().session_epoch
        }
    }
    // 복호화 중 새로 요청한 긴급 잠금은 이전 해제 요청보다 우선한다.
    pub(crate) fn unlock_if_current(&self, epoch: u64) -> Result<(), GateError> {
        let mut state = self.checked()?;
        if state.seal().session_epoch != epoch {
            return Err(GateError::SessionInvalidated);
        }
        state.emergency_locked = false;
        Ok(())
    }
    pub(crate) fn is_emergency_locked(&self) -> bool {
        self.checked().map_or(true, |s| s.emergency_locked)
    }
    pub(crate) fn bump_session_epoch(&self) -> u64 {
        let mut state = self.state_for_update();
        let slot = state.seal_mut();
        slot.session_epoch = slot.session_epoch.wrapping_add(1);
        slot.session_epoch
    }
    pub(crate) fn session_epoch(&self) -> u64 {
        self.state_for_update().seal().session_epoch
    }
    pub(crate) fn wallet_epoch(&self) -> u64 {
        self.state_for_update().wallet_epoch
    }
    pub(crate) fn bump_wallet_epoch(&self, _permit: &FinancePermit<'_>) -> u64 {
        let mut state = self.state_for_update();
        state.wallet_epoch = state.wallet_epoch.wrapping_add(1);
        let slot = state.seal_mut();
        slot.session_epoch = slot.session_epoch.wrapping_add(1);
        state.wallet_epoch
    }

    pub(crate) fn validate_session(&self, expected_session_epoch: u64) -> Result<(), GateError> {
        let state = self.checked()?;
        let seal = state.seal();
        if seal.seal_blocked {
            return Err(GateError::SealBlocked);
        }
        if state.emergency_locked {
            return Err(GateError::EmergencyLocked);
        }
        if seal.session_epoch != expected_session_epoch {
            return Err(GateError::SessionInvalidated);
        }
        Ok(())
    }

    pub(crate) fn validate_before_commit(
        &self,
        permit: &FinancePermit<'_>,
        require_session: bool,
    ) -> Result<(), GateError> {
        let state = self.checked()?;
        let seal = state.seal();
        if !permit.active_in(self, state.phase) {
            return Err(GateError::SessionInvalidated);
        }
        if state.emergency_locked && permit.op.requires_unlocked() {
            return Err(GateError::EmergencyLocked);
        }
        if seal.seal_blocked || seal.policy_epoch != permit.policy_epoch {
            return Err(GateError::SealBlocked);
        }
        if state.wallet_epoch != permit.wallet_epoch() {
            return Err(GateError::WalletChanged);
        }
        // 세션 잠금 안에서도 게이트를 검사하므로 두 잠금을 역순으로 잡지 않는다.
        if require_session && seal.session_epoch != permit.session_epoch() {
            return Err(GateError::SessionInvalidated);
        }
        drop(state);
        if require_session && !crate::session::is_live(permit.session_epoch()) {
            return Err(GateError::SessionInvalidated);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) static TEST_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests;

#[cfg(test)]
mod integration_tests;
