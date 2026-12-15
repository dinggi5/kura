use super::{read_settings_for_update, save_settings, Settings};
use crate::policy::WalletOwner;
use crate::wallet::identity::current_root_owner;
use std::sync::{Mutex, MutexGuard};

// 앱 관리 필드도 같은 파일을 쓰므로 읽기부터 교체까지 직렬화한다.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn settings_guard() -> MutexGuard<'static, ()> {
    SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

impl Settings {
    pub(crate) fn wallet_owner_matches(&self, owner: &WalletOwner) -> bool {
        self.wallet_owner
            .as_deref()
            .and_then(|s| WalletOwner::parse(s).ok())
            .as_ref()
            == Some(owner)
    }

    fn reset_auto(&mut self) {
        self.auto_trusted_only = true;
        self.auto_approve_usdc = "0".into();
        for limits in self.limits_by_chain.values_mut() {
            limits.auto_approve_usdc = "0".into();
        }
    }

    pub(super) fn stamp_owner(&mut self) {
        let owner = current_root_owner().ok();
        if self.wallet_owner.is_some()
            && !owner.as_ref().is_some_and(|o| self.wallet_owner_matches(o))
        {
            self.reset_auto();
        }
        self.wallet_owner = owner.map(|o| o.to_string());
    }

    pub(super) fn for_form(mut self) -> Self {
        if self.wallet_owner.is_none() {
            self.reset_auto();
        }
        self.stamp_owner();
        self
    }

    pub(super) fn prepare_edit(&mut self, form: &Settings) -> Result<(), String> {
        let Ok(owner) = current_root_owner() else {
            self.reset_auto();
            return Ok(());
        };
        if form.wallet_owner.is_some() && !form.wallet_owner_matches(&owner) {
            return Err(crate::finance::GateError::WalletChanged.user_message());
        }
        if !self.wallet_owner_matches(&owner) {
            self.reset_auto();
            self.wallet_owner = Some(owner.to_string());
        }
        Ok(())
    }
}

pub(crate) fn bind_wallet_owner_and_reset_auto(owner: &WalletOwner) -> Result<(), String> {
    let _guard = settings_guard();
    // 손상된 설정은 복구 화면에 남기고 자율 결제는 차단한다.
    let Some(settings) = read_settings_for_update() else {
        return Ok(());
    };
    let mut settings = settings.hydrated();
    settings.wallet_owner = Some(owner.to_string());
    settings.reset_auto();
    save_settings(&settings)
}
