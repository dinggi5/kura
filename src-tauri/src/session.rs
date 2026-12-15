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
use crate::ipc::{read_request, PaymentResult};
use crate::limits::parse_usdc_nonneg;
use crate::notify::{auto_pay_notice, show_notification};
use crate::settings::{read_settings, Settings};
use crate::store::now_secs;
use crate::transfer::do_send_usdc;
use crate::trusted::is_trusted;
use crate::wallet::{
    active_account_index, decrypt_wallet, read_encrypted, signer_for_account, with_pinned_account,
};
use crate::x402::do_sign_x402;

/// 자율 승인 불가 신호(프론트엔드가 사람 승인 모달로 전환한다).
pub(crate) const NEEDS_PASSWORD: &str = "NEEDS_PASSWORD";

/// 잠금 해제된 세션 키를 메모리에만 보관한다.
#[derive(Default)]
pub(crate) struct SessionKey(pub(crate) Mutex<Option<SessionInner>>);

pub(crate) struct SessionInner {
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

/// 세션에 보관된 니모닉으로 현재 활성 계정의 서명자를 생성한다(세션은 지갑의 모든 파생 계정에 공통 적용).
/// 호출 시점에 유휴 타임아웃이 지났으면 세션을 제거하고 None을 반환하며, 유효하면 마지막 활동 시각을 갱신한다.
fn session_signer(state: &SessionKey, idle_secs: u64) -> Option<PrivateKeySigner> {
    let phrase = {
        let mut g = state.0.lock().ok()?;
        let expired = g
            .as_ref()
            .map(|inner| idle_secs > 0 && now_secs().saturating_sub(inner.last_active) > idle_secs)
            .unwrap_or(true);
        if expired {
            *g = None;
            return None;
        }
        let inner = g.as_mut()?;
        inner.last_active = now_secs();
        inner.mnemonic.clone()
    };
    signer_for_account(&phrase, active_account_index()).ok()
}

/// 비밀번호를 검증해 세션을 잠금 해제하고 니모닉을 메모리에 보관한다.
#[tauri::command]
pub(crate) fn unlock_session(
    password: String,
    session: tauri::State<'_, SessionKey>,
) -> Result<(), String> {
    let password = Zeroizing::new(password);
    let w = read_encrypted()?;
    let phrase = decrypt_wallet(&w, &password)?;
    crate::wallet::maybe_upgrade_kdf(&w, &phrase, &password); // 구 KDF(v2)면 v3로 업그레이드
    let mut g = session
        .0
        .lock()
        .map_err(|_| ts!("세션 상태 잠금 실패", "Couldn't read the session state").to_string())?;
    *g = Some(SessionInner {
        mnemonic: phrase,
        last_active: now_secs(),
    });
    Ok(())
}

/// 세션을 수동으로 잠그고 메모리의 키를 즉시 소멸시킨다.
#[tauri::command]
pub(crate) fn lock_session(session: tauri::State<'_, SessionKey>) {
    if let Ok(mut g) = session.0.lock() {
        *g = None;
    }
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

/// 현재 세션 상태를 반환한다. 호출 시점에 유휴 타임아웃이 지났으면 세션을 제거하며, 단순 조회이므로 `last_active`는 갱신하지 않는다.
#[tauri::command]
pub(crate) fn session_status(session: tauri::State<'_, SessionKey>) -> SessionStatus {
    let settings = read_settings();
    let idle = auto_lock_secs(&settings);
    let (unlocked, remaining) = match session.0.lock() {
        Ok(mut g) => match g.as_ref() {
            Some(inner) => {
                let elapsed = now_secs().saturating_sub(inner.last_active);
                if idle > 0 && elapsed > idle {
                    *g = None;
                    (false, 0)
                } else {
                    let rem = if idle > 0 {
                        idle.saturating_sub(elapsed)
                    } else {
                        0
                    };
                    (true, rem)
                }
            }
            None => (false, 0),
        },
        Err(_) => (false, 0),
    };
    let limits = settings.limits_for(active_chain().chain_id);
    SessionStatus {
        unlocked,
        remaining_secs: remaining,
        auto_limit: limits.auto_approve_usdc,
    }
}

/// 대기 중인 AI 결제 요청을 자율 승인으로 처리한다.
/// 조건을 충족하지 못하면 `NEEDS_PASSWORD`를 반환해 사람 승인 모달로 넘긴다.
#[tauri::command]
pub(crate) async fn auto_approve_payment(
    id: String,
    session: tauri::State<'_, SessionKey>,
) -> Result<PaymentResult, String> {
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
        with_pinned_account(account, auto_approve_pinned(req, session)),
    )
    .await
}

/// 체인·계정이 고정된 상태에서 자율 승인 조건을 검사하고 실행한다.
async fn auto_approve_pinned(
    req: crate::ipc::PaymentRequest,
    session: tauri::State<'_, SessionKey>,
) -> Result<PaymentResult, String> {
    // USDC 자율 한도 검사(음수 한도는 비활성, 음수 금액은 오류 처리).
    let chain = active_chain();
    let dec = chain.usdc_decimals;
    let settings = read_settings();
    let limits = settings.limits_for(chain.chain_id);
    let auto_limit: U256 =
        parse_usdc_nonneg(&limits.auto_approve_usdc, dec).unwrap_or(U256::ZERO);
    let amount: U256 = parse_usdc_nonneg(&req.amount, dec)?;
    if !within_auto_limit(&req.token, amount, auto_limit) {
        return Err(NEEDS_PASSWORD.into());
    }

    // 신뢰 주소 전용 모드에서는 사람 승인 이력이 없는 주소로 자율 결제하지 않는다.
    if settings.auto_trusted_only && !is_trusted(&req.to) {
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
    let _in_flight = crate::ipc::begin_approval(&req)?;
    // 모든 실행 결과는 사람 승인과 동일하게 finish_approval로 기록한다.
    let outcome = auto_work(&req, &session, &settings).await;
    let result = crate::ipc::finish_approval(&req, outcome)?;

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
    req: &crate::ipc::PaymentRequest,
    session: &tauri::State<'_, SessionKey>,
    settings: &Settings,
) -> Result<PaymentResult, String> {
    let idle = auto_lock_secs(settings);
    let signer = session_signer(session, idle).ok_or_else(|| NEEDS_PASSWORD.to_string())?;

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
            let payment = do_sign_x402(&signer, req.to.clone(), req.amount.clone()).await?;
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
            do_send_usdc(&signer, req.to.clone(), req.amount.clone()).await,
        ),
        _ => Err(NEEDS_PASSWORD.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // USDC 결제이고 한도(>0) 이하일 때만 자율 승인을 허용한다.
    #[test]
    fn within_auto_limit_gating() {
        let one = U256::from(1_000_000u64);
        let two = U256::from(2_000_000u64);
        assert!(within_auto_limit("USDC", one, two));
        assert!(within_auto_limit("USDC", two, two));
        assert!(!within_auto_limit("USDC", two, one));
        assert!(!within_auto_limit("USDC", one, U256::ZERO));
        assert!(!within_auto_limit("ETH", one, two));
    }

    // 자동 잠금(분) 초 환산 및 파싱 실패 시 기본값(30분) 폴백을 검증한다.
    #[test]
    fn auto_lock_secs_converts_minutes() {
        let mut s = Settings {
            auto_lock_mins: "30".into(),
            ..Default::default()
        };
        assert_eq!(auto_lock_secs(&s), 1800);
        s.auto_lock_mins = "0".into();
        assert_eq!(auto_lock_secs(&s), 0);
        s.auto_lock_mins = "쓰레기".into();
        assert_eq!(auto_lock_secs(&s), 1800);
    }
}
