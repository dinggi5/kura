// 자율 결제 세션 — 메모리 내 복호화 키 관리 및 소액 자동 승인.
//
// 보안 불변식:
//   - 복호화된 니모닉은 `Zeroizing`으로 RAM에만 보관하며 디스크에 평문 저장하지 않는다.
//   - 한 번 잠금 해제된 세션은 같은 지갑에서 파생되는 모든 계정에 공통 적용된다.
//   - 앱 종료·긴급 잠금·수동 잠금 시 즉시 소멸하며, 서명·제출·인가 공개 직전에 유휴 만료를 검사한다.
//   - 한도 초과·ETH 송금·`auto_trusted_only` 활성화 시 미신뢰 주소·반복 결제·에이전트 불일치 요청은 사람 승인으로 넘긴다.
//   - 자율 승인도 `do_send`/`do_sign_x402`를 거쳐 긴급 잠금·단일/일일 한도·내역 기록이 동일하게 적용된다.

use crate::i18n::ts;
use alloy::primitives::U256;
use serde::Serialize;
use std::sync::Mutex;
use zeroize::Zeroizing;

use crate::finance::{GateError, FINANCE_GATE};
use crate::policy::WalletOwner;
use crate::seal::gate::{session_settings, VerifiedPolicy, BLOCKED};
use crate::settings::Settings;
#[cfg(test)]
use crate::store::now_secs;
use crate::wallet::identity::current_root_owner;
use crate::wallet::{
    active_account_index, decrypt_protected,
    protection::{VerifiedSigners, WalletProtection},
    read_encrypted,
};
use std::time::Instant;

/// 자율 승인 불가 신호(프론트엔드가 사람 승인 모달로 전환한다).
pub(crate) const NEEDS_PASSWORD: &str = "NEEDS_PASSWORD";

static SESSION: Mutex<Option<SessionKey>> = Mutex::new(None);

/// 세션 끊기와 자율 결제 서명 공개를 직렬화한다. 잠금이 끝난 뒤에는 앞서 확인을 통과한 공개도 나가지 않는다.
static RELEASE: Mutex<()> = Mutex::new(());

pub(crate) fn release_guard() -> std::sync::MutexGuard<'static, ()> {
    RELEASE.lock().unwrap_or_else(|e| e.into_inner())
}

struct SessionKey {
    root_owner: WalletOwner,
    fingerprint: [u8; 32],
    wallet_epoch: u64,
    session_epoch: u64,
    /// 복호화된 니모닉(Drop 시 메모리 zeroize).
    mnemonic: Zeroizing<String>,
    last_active: Instant,
    idle: u64,
    #[cfg(test)]
    test_dir: Option<std::path::PathBuf>,
}

/// 자동 잠금 시간(분)을 초로 변환한다. 0은 비활성, 파싱 실패 시 안전 측 기본값(30분)을 사용한다.
pub(crate) fn auto_lock_secs(settings: &Settings) -> u64 {
    settings
        .auto_lock_mins
        .trim()
        .parse::<u64>()
        .unwrap_or(30)
        .saturating_mul(60)
}

/// USDC 결제이며 자율 한도(0 초과) 이하인지 판정한다.
fn within_auto_limit(token: &str, amount: U256, auto_limit: U256) -> bool {
    token == "USDC" && !auto_limit.is_zero() && amount <= auto_limit
}

impl SessionKey {
    fn valid(&self, owner: &WalletOwner, now: Instant, idle: u64) -> bool {
        #[cfg(test)]
        if self.test_dir != crate::store::test_dir::get() {
            return false;
        }
        self.root_owner == *owner
            && self.wallet_epoch == FINANCE_GATE.wallet_epoch()
            && FINANCE_GATE.validate_session(self.session_epoch).is_ok()
            && (idle == 0 || now.saturating_duration_since(self.last_active).as_secs() < idle)
    }
}

pub(crate) fn session_signer(owner: &WalletOwner, idle: u64) -> Option<VerifiedSigners> {
    if crate::lock::is_locked() {
        return None;
    }
    let w = read_encrypted().ok()?;
    let current = crate::wallet::identity::root_owner_from_encrypted(&w).ok()?;
    let phrase = {
        let mut g = SESSION.lock().ok()?;
        let inner = g.as_mut()?;
        inner.idle = idle;
        let now = Instant::now();
        if inner.fingerprint != w.fingerprint()
            || current != *owner
            || !inner.valid(&current, now, idle)
        {
            FINANCE_GATE.bump_session_epoch();
            *g = None;
            return None;
        }
        inner.mnemonic.clone()
    };
    w.signers(&phrase, active_account_index()).ok()
}

/// 유휴 시간이 지난 세션을 지우고 세대를 올린다. 조회만 하는 경로도 만료를 남겨 다음 해제가 새 세대로 시작하게 한다.
fn expire(g: &mut Option<SessionKey>, now: Instant) {
    if g
        .as_ref()
        .is_some_and(|key| !key.valid(&key.root_owner, now, key.idle))
    {
        FINANCE_GATE.bump_session_epoch();
        *g = None;
    }
}

fn unlock_epochs() -> Result<(u64, u64), String> {
    if let Ok(mut g) = SESSION.lock() {
        expire(&mut g, Instant::now());
    }
    if crate::lock::is_locked() {
        return Err(GateError::EmergencyLocked.user_message());
    }
    Ok((FINANCE_GATE.session_epoch(), FINANCE_GATE.wallet_epoch()))
}

fn unlock(
    password: Zeroizing<String>,
    (session_epoch, wallet_epoch): (u64, u64),
) -> Result<(), String> {
    let w = read_encrypted()?;
    let decrypted = decrypt_protected(&w, &password)?;
    let prepared = if decrypted.protection == WalletProtection::Legacy {
        Some(w.prepare_v4(&password, &decrypted)?)
    } else {
        None
    };
    let permit = crate::finance::wallet_mutation()?;
    if permit.wallet_epoch() != wallet_epoch || permit.session_epoch() != session_epoch {
        return Err(GateError::SessionInvalidated.user_message());
    }
    let w = if let Some(prepared) = prepared {
        crate::seal::upgrade_legacy(&w, prepared, &decrypted.phrase)?
    } else {
        w
    };
    let keys = w.signers(&decrypted.phrase, w.active_account().index)?;
    let policy = VerifiedPolicy::verify(&keys).map_err(|_| BLOCKED)?;
    store_session(SessionKey {
        root_owner: keys.owner,
        fingerprint: keys.fingerprint,
        wallet_epoch,
        session_epoch,
        mnemonic: decrypted.phrase,
        last_active: Instant::now(),
        idle: policy.auto_lock_secs,
        #[cfg(test)]
        test_dir: crate::store::test_dir::get(),
    })
}

fn store_session(key: SessionKey) -> Result<(), String> {
    let mut g = SESSION
        .lock()
        .map_err(|_| ts!("세션 상태를 읽지 못했습니다", "Couldn't read the session state").to_string())?;
    if FINANCE_GATE.wallet_epoch() != key.wallet_epoch
        || read_encrypted()?.fingerprint() != key.fingerprint
        || current_root_owner()? != key.root_owner
    {
        return Err(GateError::WalletChanged.user_message());
    }
    if crate::lock::is_locked() {
        return Err(GateError::EmergencyLocked.user_message());
    }
    FINANCE_GATE
        .validate_session(key.session_epoch)
        .map_err(|e| e.user_message())?;
    *g = Some(key);
    Ok(())
}

#[tauri::command]
pub(crate) async fn unlock_session(password: String) -> Result<(), String> {
    let password = Zeroizing::new(password);
    let epochs = unlock_epochs()?;
    tokio::task::spawn_blocking(move || {
        unlock(password, epochs)?;
        crate::worker::on_session_unlocked();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
pub(crate) fn unlock_for_test() -> Result<(), String> {
    unlock(Zeroizing::new("pw".into()), unlock_epochs()?)
}

pub(crate) fn is_live(epoch: u64) -> bool {
    SESSION.lock().is_ok_and(|mut session| {
        expire(&mut session, Instant::now());
        session.as_ref().is_some_and(|key| key.session_epoch == epoch)
    })
}

fn record_activity(epoch: u64) {
    if let Ok(mut session) = SESSION.lock() {
        if let Some(key) = session.as_mut().filter(|key| key.session_epoch == epoch) {
            let now = Instant::now();
            if key.valid(&key.root_owner, now, key.idle) {
                key.last_active = now;
            }
        }
    }
}

pub(crate) fn clear() {
    let _release = release_guard();
    FINANCE_GATE.bump_session_epoch();
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(test)]
    if let Some(dir) = crate::store::test_dir::get() {
        if guard.as_ref().and_then(|k| k.test_dir.as_ref()) != Some(&dir) {
            return;
        }
    }
    *guard = None;
}

/// 테스트 폴더 정리 시 해당 폴더에 묶인 세션만 제거한다.
#[cfg(test)]
pub(crate) fn clear_test_dir(dir: &std::path::Path) {
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().and_then(|k| k.test_dir.as_deref()) == Some(dir) {
        *guard = None;
    }
}

#[tauri::command]
pub(crate) fn lock_session() {
    clear();
}

/// 프론트엔드용 자율 결제 세션 상태.
#[derive(Serialize)]
pub(crate) struct SessionStatus {
    #[serde(default)]
    pub(crate) verification_required: bool,
    /// 재시작 직후 미확인 봉인에서 자율 건당 한도만 있고 하루 한도가 비어 안내가 필요한 상태.
    #[serde(default)]
    pub(crate) daily_limit_required: bool,
    pub(crate) unlocked: bool,
    /// 자동 잠금까지 남은 초(유휴 잠금 비활성 또는 잠금 상태면 0).
    remaining_secs: u64,
    /// 자율 결제 한도(USDC, "0"이면 비활성).
    auto_limit: String,
    /// 자율 결제 하루 한도(USDC, "0"이면 비활성).
    auto_daily_limit: String,
    /// 오늘 자율 결제로 쓴 USDC.
    auto_spent_today: String,
}

impl SessionStatus {
    fn locked(verification_required: bool, daily_limit_required: bool) -> Self {
        Self {
            verification_required,
            daily_limit_required,
            unlocked: false,
            remaining_secs: 0,
            auto_limit: "0".into(),
            auto_daily_limit: "0".into(),
            auto_spent_today: "0".into(),
        }
    }
}

fn auto_spent_display(chain_id: u64, owner: &WalletOwner) -> String {
    let decimals = crate::chain::chain_by_id(chain_id).map_or(6, |c| c.usdc_decimals);
    crate::limits::auto_spent_today(chain_id, owner)
        .ok()
        .and_then(|v| alloy::primitives::utils::format_units(v, decimals).ok())
        .map_or_else(|| "0".into(), |s| s.trim_end_matches('0').trim_end_matches('.').into())
}

/// 현재 세션 상태를 반환한다. 호출 시점에 유휴 타임아웃이 지났으면 세션을 제거하며, 단순 조회이므로 `last_active`는 갱신하지 않는다.
#[tauri::command]
pub(crate) fn session_status() -> SessionStatus {
    let owner = current_root_owner().ok();
    let Ok(settings) = session_settings() else {
        let (verify, daily) = crate::seal::gate::unverified_autopay_notice();
        return SessionStatus::locked(verify, daily);
    };
    let owner_matches = owner
        .as_ref()
        .is_some_and(|o| settings.wallet_owner_matches(o));
    let idle = auto_lock_secs(&settings);
    let now = Instant::now();
    let (unlocked, remaining) = match SESSION.lock() {
        Ok(mut g) => match g.as_ref() {
            Some(inner)
                if owner.as_ref().is_some_and(|o| inner.valid(o, now, idle))
                    && !crate::lock::is_locked() =>
            {
                (
                    true,
                    idle.saturating_sub(now.saturating_duration_since(inner.last_active).as_secs()),
                )
            }
            Some(_) => {
                FINANCE_GATE.bump_session_epoch();
                *g = None;
                (false, 0)
            }
            None => (false, 0),
        },
        Err(_) => (false, 0),
    };
    let Some(owner) = owner.filter(|_| owner_matches) else {
        return SessionStatus {
            unlocked,
            remaining_secs: remaining,
            ..SessionStatus::locked(false, false)
        };
    };
    let limits = settings.limits_for(settings.chain_id);
    SessionStatus {
        verification_required: false,
        daily_limit_required: false,
        unlocked,
        remaining_secs: remaining,
        auto_limit: limits.auto_approve_usdc,
        auto_daily_limit: limits.auto_daily_usdc,
        auto_spent_today: auto_spent_display(settings.chain_id, &owner),
    }
}

/// 무인 결제가 지금 진행될 수 있는지: 세션 열림 · 전역/자율 4종 한도 유효 · 지출 기록 복구일 아님.
pub(crate) fn is_autopay_ready(chain_id: u64) -> bool {
    let s = session_status();
    if !s.unlocked || crate::lock::is_locked() || FINANCE_GATE.seal_blocked() {
        return false;
    }
    let Ok(settings) = session_settings() else {
        return false;
    };
    let limits = settings.limits_for(chain_id);
    let dec = crate::chain::chain_by_id(chain_id).map_or(6, |c| c.usdc_decimals);
    let (Ok(single), Ok(daily), Ok(per_tx), Ok(auto_daily)) = (
        crate::limits::parse_usdc_nonneg(&limits.single_usdc, dec),
        crate::limits::parse_usdc_nonneg(&limits.daily_usdc, dec),
        crate::limits::parse_usdc_nonneg(&limits.auto_approve_usdc, dec),
        crate::limits::parse_usdc_nonneg(&limits.auto_daily_usdc, dec),
    ) else {
        return false;
    };
    autopay::effective_auto_caps(single, daily, per_tx, auto_daily).is_some()
        && crate::limits::is_autopay_recovered(chain_id) == Ok(false)
}

mod autopay;
mod headless;
pub(crate) use autopay::*;
pub(crate) use headless::{try_headless_auto, HeadlessOutcome};
#[cfg(test)]
mod tests;
