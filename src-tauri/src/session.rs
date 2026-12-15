// 자율 결제 세션 — 메모리 내 복호화 키 관리 및 소액 자동 승인.
//
// 보안 불변식:
//   - 복호화된 니모닉은 `Zeroizing`으로 RAM에만 보관하며 디스크에 평문 저장하지 않는다.
//   - 한 번 잠금 해제된 세션은 같은 지갑에서 파생되는 모든 계정에 공통 적용된다.
//   - 앱 종료·긴급 잠금·수동 잠금 시 즉시 소멸하며, 유휴 타임아웃은 다음 `session_signer`/`session_status` 호출 시 검사해 제거한다.
//   - 한도 초과·ETH 송금·`auto_trusted_only` 활성화 시 미신뢰 주소·반복 결제·에이전트 불일치 요청은 사람 승인으로 넘긴다.
//   - 자율 승인도 `do_send_usdc`/`do_sign_x402`를 거쳐 긴급 잠금·단일/일일 한도·내역 기록이 동일하게 적용된다.

use crate::i18n::ts;
use alloy::primitives::U256;
use alloy::signers::local::PrivateKeySigner;
use serde::Serialize;
use std::sync::Mutex;
use zeroize::Zeroizing;

use crate::chain::active_chain;
use crate::finance::{FinanceOp, FinancePermit, GateError, FINANCE_GATE};
use crate::ipc::{read_request, PaymentResult};
use crate::limits::parse_usdc_nonneg;
use crate::notify::{auto_pay_notice, show_notification};
use crate::policy::WalletOwner;
use crate::settings::{read_settings, settings_guard, Settings};
use crate::store::now_secs;
use crate::transfer::do_send_usdc;
use crate::trusted::is_trusted_for_owner;
use crate::wallet::identity::{current_root_owner, verify_encrypted_and_derive};
use crate::wallet::{active_account_index, decrypt_wallet, read_encrypted, with_pinned_account};
use crate::x402::do_sign_x402;

/// 자율 승인 불가 신호(프론트엔드가 사람 승인 모달로 전환한다).
pub(crate) const NEEDS_PASSWORD: &str = "NEEDS_PASSWORD";

static SESSION: Mutex<Option<SessionKey>> = Mutex::new(None);

struct SessionKey {
    root_owner: WalletOwner,
    wallet_epoch: u64,
    session_epoch: u64,
    /// 복호화된 니모닉(Drop 시 메모리 zeroize).
    mnemonic: Zeroizing<String>,
    /// 마지막 자율 결제 시각(유닉스 초, 유휴 타임아웃 계산용).
    last_active: u64,
}

/// 자동 잠금 시간(분)을 초로 변환한다. 0은 비활성, 파싱 실패 시 안전 측 기본값(30분)을 사용한다.
fn auto_lock_secs(settings: &Settings) -> u64 {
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
    fn valid(&self, owner: &WalletOwner, now: u64, idle: u64) -> bool {
        self.root_owner == *owner
            && self.wallet_epoch == FINANCE_GATE.wallet_epoch()
            && FINANCE_GATE.validate_session(self.session_epoch).is_ok()
            && (idle == 0 || now.saturating_sub(self.last_active) < idle)
    }
}

fn session_signer(owner: &WalletOwner, idle: u64) -> Option<PrivateKeySigner> {
    let w = read_encrypted().ok()?;
    let current = crate::wallet::identity::root_owner_from_encrypted(&w).ok()?;
    let phrase = {
        let mut g = SESSION.lock().ok()?;
        let inner = g.as_mut()?;
        let now = now_secs();
        if current != *owner || !inner.valid(&current, now, idle) {
            FINANCE_GATE.bump_session_epoch();
            *g = None;
            return None;
        }
        inner.last_active = now;
        inner.mnemonic.clone()
    };
    verify_encrypted_and_derive(&phrase, &w, active_account_index())
        .ok()
        .map(|(_, signer)| signer)
}

fn unlock_epochs() -> Result<(u64, u64), String> {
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
    let phrase = decrypt_wallet(&w, &password)?;
    let (root_owner, _) = verify_encrypted_and_derive(&phrase, &w, w.active_account().index)?;
    let _permit = crate::finance::wallet_mutation()?;
    crate::wallet::maybe_upgrade_kdf(&w, &phrase, &password);
    store_session(SessionKey {
        root_owner,
        wallet_epoch,
        session_epoch,
        mnemonic: phrase,
        last_active: now_secs(),
    })
}

fn store_session(key: SessionKey) -> Result<(), String> {
    let mut g = SESSION
        .lock()
        .map_err(|_| ts!("세션 상태 잠금 실패", "Couldn't read the session state").to_string())?;
    if FINANCE_GATE.wallet_epoch() != key.wallet_epoch || current_root_owner()? != key.root_owner {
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
    tokio::task::spawn_blocking(move || unlock(password, epochs))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) fn clear() {
    FINANCE_GATE.bump_session_epoch();
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[tauri::command]
pub(crate) fn lock_session() {
    clear();
}

/// 프론트엔드용 자율 결제 세션 상태.
#[derive(Serialize)]
pub(crate) struct SessionStatus {
    unlocked: bool,
    /// 자동 잠금까지 남은 초(유휴 잠금 비활성 또는 잠금 상태면 0).
    remaining_secs: u64,
    /// 자율 결제 한도(USDC, "0"이면 비활성).
    auto_limit: String,
}

// 설정을 읽고 소유자를 확인하는 사이에 다른 창이 초기화 대기 상태를 해제하지 못하게 한다.
fn session_settings(owner: Option<&WalletOwner>) -> (Settings, bool) {
    let _guard = settings_guard();
    let settings = read_settings();
    let matches = owner.is_some_and(|o| settings.wallet_owner_matches(o));
    (settings, matches)
}

/// 현재 세션 상태를 반환한다. 호출 시점에 유휴 타임아웃이 지났으면 세션을 제거하며, 단순 조회이므로 `last_active`는 갱신하지 않는다.
#[tauri::command]
pub(crate) fn session_status() -> SessionStatus {
    let owner = current_root_owner().ok();
    let (settings, owner_matches) = session_settings(owner.as_ref());
    let idle = auto_lock_secs(&settings);
    let now = now_secs();
    let (unlocked, remaining) = match SESSION.lock() {
        Ok(mut g) => match g.as_ref() {
            Some(inner)
                if owner.as_ref().is_some_and(|o| inner.valid(o, now, idle))
                    && !crate::lock::is_locked() =>
            {
                (
                    true,
                    idle.saturating_sub(now.saturating_sub(inner.last_active)),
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
    let limits = settings.limits_for(active_chain().chain_id);
    SessionStatus {
        unlocked,
        remaining_secs: remaining,
        auto_limit: if owner_matches {
            limits.auto_approve_usdc
        } else {
            "0".into()
        },
    }
}

/// 대기 중인 AI 결제 요청을 자율 승인으로 처리한다.
/// 조건을 충족하지 못하면 `NEEDS_PASSWORD`를 반환해 사람 승인 모달로 넘긴다.
#[tauri::command]
pub(crate) async fn auto_approve_payment(id: String) -> Result<PaymentResult, String> {
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::AutoApproval)
        .map_err(|e| e.user_message())?;
    let req = read_request().ok_or(ts!(
        "대기 중인 결제 요청이 없습니다",
        "There's no payment request waiting"
    ))?;
    if req.id != id {
        return Err(ts!(
            "요청 ID가 일치하지 않습니다",
            "That request ID doesn't match"
        )
        .into());
    }
    crate::ipc::ensure_request_chain(&req)?;
    crate::ipc::ensure_request_account(&req)?;

    // 요청 시점의 체인·계정을 태스크 전체에 고정한다(await 도중 설정 변경으로 다른 체인·계정에 서명되는 것을 방지).
    // chain_id 0인 구 요청은 현재 활성 체인을 사용한다.
    let pinned = if req.chain_id != 0 {
        req.chain_id
    } else {
        active_chain().chain_id
    };
    let account = crate::ipc::request_account_index(&req);
    crate::chain::with_pinned_chain(
        pinned,
        with_pinned_account(account, auto_approve_pinned(req, permit)),
    )
    .await
}

/// 체인·계정이 고정된 상태에서 자율 승인 조건을 검사하고 실행한다.
async fn auto_approve_pinned(
    req: crate::ipc::PaymentRequest,
    permit: FinancePermit<'_>,
) -> Result<PaymentResult, String> {
    // USDC 자율 한도 검사(음수 한도는 비활성, 음수 금액은 오류 처리).
    let chain = active_chain();
    let dec = chain.usdc_decimals;
    let root_owner = current_root_owner().map_err(|_| NEEDS_PASSWORD)?;
    let (settings, owner_matches) = session_settings(Some(&root_owner));
    if !owner_matches {
        return Err(NEEDS_PASSWORD.into());
    }
    let limits = settings.limits_for(chain.chain_id);
    let auto_limit: U256 = parse_usdc_nonneg(&limits.auto_approve_usdc, dec).unwrap_or(U256::ZERO);
    let amount: U256 = parse_usdc_nonneg(&req.amount, dec)?;
    if !within_auto_limit(&req.token, amount, auto_limit) {
        return Err(NEEDS_PASSWORD.into());
    }

    // 신뢰 주소 전용 모드에서는 사람 승인 이력이 없는 주소로 자율 결제하지 않는다.
    if settings.auto_trusted_only && !is_trusted_for_owner(chain.chain_id, &root_owner, &req.to) {
        return Err(NEEDS_PASSWORD.into());
    }

    // ERC-8004 에이전트 대조가 불일치하면 경고 확인을 위해 사람 승인으로 넘긴다.
    if crate::ipc::agent_contradicts(req.agent.as_ref()) {
        return Err(NEEDS_PASSWORD.into());
    }

    // 최근 동일 결제(불명 상태 포함) 반복 또는 내역 읽기 실패 시 이중 지출 방지를 위해 사람 승인으로 넘긴다.
    if crate::history::autopay_needs_human_for_repeat(&req.token, &req.to, &req.amount) {
        return Err(NEEDS_PASSWORD.into());
    }

    // 결제 실행 중 워치독이 타임아웃 처리하지 않도록 진행 중 상태를 등록한다.
    let _in_flight = crate::ipc::begin_approval(&permit, &req)?;
    // 모든 실행 결과는 사람 승인과 동일하게 finish_approval로 기록한다.
    let outcome = auto_work(&permit, &root_owner, &req, &settings).await;
    let result = crate::ipc::finish_approval(&permit, &req, outcome)?;
    drop(_in_flight);
    drop(permit);

    // 승인 완료 시 OS 사후 알림을 표시한다(unknown 상태는 전송 측이 별도 경고 알림을 띄우므로 제외).
    if settings.notify_auto && result.status == "approved" {
        let notice = auto_pay_notice(
            &req.kind,
            &req.token,
            &req.amount,
            &req.to,
            &req.resource,
            settings.notify_hide_amount,
        );
        show_notification(&notice.0, &notice.1);
    }
    Ok(result)
}

/// 진행 중 잠금을 획득한 뒤 세션 키로 실제 서명·송금을 수행한다.
async fn auto_work(
    permit: &FinancePermit<'_>,
    owner: &WalletOwner,
    req: &crate::ipc::PaymentRequest,
    settings: &Settings,
) -> Result<PaymentResult, String> {
    let idle = auto_lock_secs(settings);
    let signer = session_signer(owner, idle).ok_or_else(|| NEEDS_PASSWORD.to_string())?;

    // 요청이 취소되거나 교체되지 않았는지 재확인한다.
    if read_request().map(|r| r.id).as_deref() != Some(req.id.as_str()) {
        return Err(ts!(
            "결제 요청이 이미 취소됐거나 시간이 지났어요.",
            "That payment request was already cancelled or timed out."
        )
        .into());
    }

    // 실제 실행(긴급 잠금·한도·내역은 do_*가 동일하게 적용).
    use crate::policy::{KIND_TRANSFER, KIND_X402};
    match req.kind.as_str() {
        KIND_X402 => {
            let payment = do_sign_x402(
                permit,
                owner,
                true,
                &signer,
                req.to.clone(),
                req.amount.clone(),
            )
            .await?;
            Ok(PaymentResult {
                id: req.id.clone(),
                status: "approved".into(),
                tx_hash: String::new(),
                detail: String::new(),
                x402: Some(payment),
            })
        }
        // 알 수 없는 kind는 송금으로 폴백하지 않고 사람 승인으로 넘긴다.
        KIND_TRANSFER => crate::ipc::result_from_send(
            &req.id,
            do_send_usdc(
                permit,
                owner,
                true,
                &signer,
                req.to.clone(),
                req.amount.clone(),
            )
            .await,
        ),
        _ => Err(NEEDS_PASSWORD.into()),
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
