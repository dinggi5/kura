use super::{
    diff::{Review, SealCheck, SealState},
    recovery::{self, Action},
    storage,
};
use zeroize::Zeroizing;

#[tauri::command]
pub(crate) fn seal_check() -> SealCheck {
    let _guard = storage::guard();
    let check = match Review::read() {
        Ok(r) => r.check,
        Err(_) => SealCheck::failed(SealState::Unreadable),
    };
    if check.blocked
        && check.state != SealState::Unverified
        && crate::settings::wallet_exists()
        && !crate::finance::FINANCE_GATE.seal_blocked()
    {
        super::gate::notify(true);
    }
    check
}

macro_rules! recovery_command {
    ($name:ident,$action:ident) => {
        #[tauri::command]
        pub(crate) fn $name(
            password: String,
            expected_digest: String,
        ) -> Result<SealCheck, String> {
            recovery::run(Action::$action, &Zeroizing::new(password), &expected_digest)
        }
    };
}

recovery_command!(seal_initialize, Initialize);
recovery_command!(seal_restore, Restore);
recovery_command!(seal_accept, Accept);
recovery_command!(seal_reset, Reset);
