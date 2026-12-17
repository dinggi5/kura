use super::{
    diff::{Review, SealCheck, SealState},
    recovery::{self, Action},
    storage,
};
use zeroize::Zeroizing;

#[allow(dead_code)]
#[tauri::command]
pub(crate) fn seal_check() -> SealCheck {
    let _guard = storage::guard();
    match Review::read() {
        Ok(r) => r.check,
        Err(_) => SealCheck::failed(SealState::Unreadable),
    }
}

macro_rules! recovery_command {
    ($name:ident,$action:ident) => {
        #[allow(dead_code)]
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
