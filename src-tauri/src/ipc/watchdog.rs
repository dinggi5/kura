// 생존 감시 스레드 — GUI 하트비트 기록, 고아/손상 요청 정리, 잠든 WebView 깨우기 및 무응답 복구.
// 메뉴바 상주 앱은 창이 숨겨진 동안 WebView 타이머가 억제돼 프론트 폴링이 멈출 수 있어 독립 스레드가 감시한다.

use super::approval::{approval_in_flight, dead_window_result, APPROVAL_ARBITER};
use super::delivery::{prune_attempts, record_terminal_attempt, resolve_request};
use super::{
    acquire_slot, heartbeat_path, live_request, read_locked, secs_left, PaymentRequest,
    APPROVAL_WINDOW_SECS, STALE_GRACE_SECS,
};
use crate::i18n::ts;
use crate::policy::PaymentSlot;
use crate::store::{now_secs, write_json};
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

/// GUI 생존 하트비트. MCP 는 이 파일이 신선할 때만 결제 요청을 생성한다.
#[derive(Serialize, Deserialize)]
pub(super) struct Heartbeat {
    pub(super) ts: u64,
    /// WebView 가 실제로 승인 창을 띄울 수 있는 상태인지 여부(하위 호환 기본 true).
    /// 창을 여러 번 깨워도 프론트 폴링이 복구되지 않으면 false 로 내려 MCP 가 즉시 거절하게 한다.
    #[serde(default = "ui_ok_default")]
    pub(super) ui_ok: bool,
    /// 앱이 지원하는 결제 방식 목록(하트비트 공지와 승인 처리 분기를 `policy::kinds_supported` 로 통일).
    #[serde(default = "kinds_default")]
    pub(super) kinds: Vec<String>,
    #[serde(default)]
    pub(super) capabilities: Vec<String>,
}

fn ui_ok_default() -> bool {
    true
}

/// `kinds` 필드가 없는 구버전 하트비트 호환 기본값.
fn kinds_default() -> Vec<String> {
    crate::policy::kinds_legacy()
}

/// 앱이 처리할 수 있는 결제 방식 목록(`approve_payment`·`auto_approve_payment` 와 일치).
pub(super) fn supported_kinds() -> Vec<String> {
    crate::policy::kinds_supported()
}

/// MCP가 요청 형식을 고를 때 보는 앱 지원 기능.
pub(super) fn capabilities() -> Vec<String> {
    vec![
        crate::policy::CAPABILITY_TAINT_V1.into(),
        crate::policy::CAPABILITY_HEADLESS_AUTO_V1.into(),
    ]
}

/// 하트비트 기록 주기(초, MCP 신선도 기준 10초의 1/5).
const HEARTBEAT_SECS: u64 = 2;

/// 프론트 폴링이 이 시간(초) 이상 끊기면 WebView 가 잠든 상태로 간주한다.
const FRONT_STALE_SECS: u64 = 3;

/// 잠든 프론트를 깨우기 위해 창을 다시 표시하는 최소 간격(초).
const WAKE_RETRY_SECS: u64 = 15;

/// 창을 이 횟수만큼 깨워도 폴링이 복구되지 않으면 WebView 무응답으로 판정한다(3회 ≈ 45초).
const DEAD_WAKES: u32 = 3;

/// 프론트(`main` 팝오버)의 마지막 폴링 시각(초). 0 은 아직 없음.
static LAST_POLL: AtomicU64 = AtomicU64::new(0);

/// 프론트(`main` 팝오버)의 마지막 폴링 시각을 갱신한다.
pub(super) fn record_front_poll() {
    LAST_POLL.store(now_secs(), Ordering::Relaxed);
}

/// 승인 창 시간 + 유예를 초과해 버려진 요청인지 판별한다.
/// `is_stale` 과 달리 미래 시각(시계 역전)은 MCP 가 아직 대기 중일 수 있으므로 삭제 대상에서 제외한다.
fn is_abandoned(req: &PaymentRequest) -> bool {
    let now = now_secs();
    if req.created > now.saturating_add(STALE_GRACE_SECS) {
        return false;
    }
    now.saturating_sub(req.created) > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS
}

/// 고아 요청 파일을 삭제해도 되는지 판별한다(버려진 요청이며 진행 중인 승인이 없을 때만).
pub(super) fn should_clear_request(req: Option<&PaymentRequest>, in_flight: bool) -> bool {
    match req {
        Some(r) => !in_flight && is_abandoned(r),
        None => false,
    }
}

/// 버려졌거나 오래된 손상 요청 파일을 `APPROVAL_ARBITER` 잠금 안에서 정리한다.
fn clear_dead_request() {
    let Ok(_lock) = APPROVAL_ARBITER.lock() else {
        return;
    };
    if approval_in_flight() {
        return;
    }
    let Ok(slot) = acquire_slot() else { return };
    match read_locked(&slot) {
        Some(r) if should_clear_request(Some(&r), false) => {
            let _ = slot.remove_if_mine(&r.id);
        }
        None => set_aside_if_stale_unreadable(&slot),
        _ => {}
    }
}

pub(super) fn set_aside_if_stale_unreadable(slot: &PaymentSlot) {
    let path = slot.request_path();
    let old = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() > APPROVAL_WINDOW_SECS + STALE_GRACE_SECS);
    if !old {
        return;
    }
    let name = format!("payment_request.json.broken.{}", now_secs());
    if !matches!(slot.quarantine_if_corrupt(&name), Ok(false)) {
        return;
    }
    // ID만 정상인 손상 요청도 원본을 보관한 뒤 회수한다.
    let Ok(Some(raw)) = slot.read_raw() else {
        return;
    };
    if serde_json::from_str::<PaymentRequest>(&raw).is_err() {
        if let Ok(Some(id)) = slot.pending_id() {
            if fs::hard_link(&path, path.with_file_name(name)).is_ok() {
                let _ = slot.remove_if_mine(&id);
            }
        }
    }
}

/// 요청 파일이 실제로 있을 때만 슬롯 잠금을 잡아 유휴 상태의 초당 다중 `flock`을 피한다.
/// 깨진 심볼릭 링크·권한 오류는 잠금 경로에서 정리·거절하도록 `NotFound`만 부재로 본다.
fn request_file_present() -> bool {
    let Ok(dir) = crate::store::data_dir() else {
        return false;
    };
    !matches!(
        fs::symlink_metadata(PaymentSlot::request_path_in(&dir)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    )
}

/// 하트비트 기록, 고아 요청 정리, 잠든 WebView 깨우기 및 무응답 복구를 수행하는 상주 스레드.
/// 프론트가 깨어 있으면 창을 건드리지 않아 자율 결제가 창 표시 없이 완료되도록 유지하며,
/// AppKit 창 조작은 모두 메인 스레드에서 실행한다.
fn watchdog(app: tauri::AppHandle) {
    let mut st = WatchState::default();
    let mut last_prune = 0u64;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = now_secs();
        if now.saturating_sub(last_prune) >= 3600 {
            last_prune = now;
            prune_attempts();
        }
        let live = if request_file_present() {
            // 프론트 생존 여부와 무관하게 루프 선두에서 고아 요청 파일을 정리해 single-flight 영구 차단을 막는다.
            clear_dead_request();
            // 프론트가 잠들어 있어도 창 없이 거절할 요청은 여기서 끝낸다.
            super::precheck::refuse_outside();
            // 무인 요청은 창을 깨우거나 고정하지 않고 무응답 실패 처리 대상에서도 뺀다.
            super::headless::screen(live_request())
        } else {
            None
        };
        let dismissal = live
            .as_ref()
            .map(|r| crate::tray::dismissal_for(&app, &r.id, secs_left(r, now)))
            .unwrap_or(crate::tray::Dismissal::No);
        let out = watch_tick(
            &mut st,
            TickIn {
                now,
                front_alive: now.saturating_sub(LAST_POLL.load(Ordering::Relaxed))
                    <= FRONT_STALE_SECS,
                live: live.is_some(),
                dismissal,
                can_beat: !crate::wallet::needs_setup(),
            },
        );
        if let Some(ui_ok) = out.beat {
            let _ = write_json(
                heartbeat_path().unwrap_or_default(),
                &Heartbeat {
                    ts: now,
                    ui_ok,
                    kinds: supported_kinds(),
                    capabilities: capabilities(),
                },
            );
        }
        if out.remind {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::tray::show(&handle));
        }
        // WebView 무응답 판정 시 진행 중인 승인이 없을 때만 잠금 안에서 대기 요청을 실패 처리한다.
        let mut told_dead = false;
        if out.resolve_dead {
            if let Ok(_lock) = APPROVAL_ARBITER.lock() {
                if !approval_in_flight() {
                    if let Some(req) = live_request().filter(|r| {
                        live.as_ref()
                            .is_some_and(|l| super::review::same_pending(l, r))
                    }) {
                        if let Some((r, failed)) = dead_window_result(req.id.clone()) {
                            // 신규 무응답 실패는 종결 시도 기록을 먼저 영속화한 뒤에만 결과를 전달한다.
                            if !failed || record_terminal_attempt(&req, &r).is_ok() {
                                told_dead = failed;
                                let _ = resolve_request(&req, &r);
                            }
                        }
                    }
                }
            }
        }
        if told_dead {
            crate::notify::show_notification(
                ts!("지갑 화면이 응답하지 않습니다", "The wallet window isn't responding"),
                ts!(
                    "결제 승인 창을 띄우지 못했습니다. 앱을 완전히 종료한 뒤 다시 여십시오.",
                    "A payment approval prompt couldn't be shown. Quit the app completely and open it again."
                ),
            );
        }
        if let Some(pinned) = out.set_pinned {
            let wake = out.wake;
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::tray::set_pinned(&handle, pinned);
                if wake {
                    crate::tray::show(&handle);
                }
            });
        }
    }
}

/// 감시 스레드 루프 상태.
#[derive(Default, Debug)]
pub(super) struct WatchState {
    pub(super) last_beat: u64,
    /// 마지막으로 창을 깨운 시각(0 이면 미시도).
    pub(super) last_wake: u64,
    /// 감시 스레드가 마지막으로 적용한 "항상 위" 값(프론트 활성 시 None).
    pub(super) last_pinned: Option<bool>,
    /// 창을 깨운 뒤 폴링이 돌아오지 않은 연속 횟수(폴링 시 0 으로 초기화).
    pub(super) wakes_without_poll: u32,
}

/// 감시 틱 입력 스냅샷.
pub(super) struct TickIn {
    pub(super) now: u64,
    pub(super) front_alive: bool,
    pub(super) live: bool,
    pub(super) dismissal: crate::tray::Dismissal,
    pub(super) can_beat: bool,
}

/// 감시 틱 출력 지시.
#[derive(Debug, PartialEq, Default)]
pub(super) struct TickOut {
    /// 하트비트 기록 여부 및 `ui_ok` 값.
    pub(super) beat: Option<bool>,
    /// 닫아 둔 승인 창 만료 직전 1회 재표시.
    pub(super) remind: bool,
    /// WebView 무응답으로 대기 요청 실패 처리 필요 여부.
    pub(super) resolve_dead: bool,
    /// "항상 위" 고정 적용값.
    pub(super) set_pinned: Option<bool>,
    /// 잠든 프론트를 깨우기 위해 창 표시 여부.
    pub(super) wake: bool,
}

/// 감시 스레드 1틱의 순수 판정 함수.
/// 프론트가 깨어 있으면 하트비트·만료 알림만 처리해 자율 결제가 창 없이 실행되도록 둔다.
pub(super) fn watch_tick(st: &mut WatchState, i: TickIn) -> TickOut {
    use crate::tray::Dismissal;
    let mut out = TickOut::default();
    if i.front_alive {
        st.wakes_without_poll = 0;
    }
    // 마지막 깨움에도 폴링 복구 유예(`WAKE_RETRY_SECS`)를 준 뒤 WebView 무응답으로 판정한다.
    let ui_ok =
        st.wakes_without_poll < DEAD_WAKES || i.now.saturating_sub(st.last_wake) < WAKE_RETRY_SECS;
    // 지갑 설정이 완료돼 승인 창을 띄울 수 있는 상태일 때만 하트비트를 기록한다.
    if i.now.saturating_sub(st.last_beat) >= HEARTBEAT_SECS && i.can_beat {
        st.last_beat = i.now;
        out.beat = Some(ui_ok);
    }
    // 닫아 둔 승인 창의 만료 직전 재표시는 프론트 생사와 무관하게 처리한다.
    if i.dismissal == Dismissal::Remind {
        st.last_wake = i.now;
        out.remind = true;
    }
    if i.front_alive {
        st.last_pinned = None;
        return out;
    }
    let pinned = i.live;
    if !pinned {
        st.last_wake = 0;
    }
    // 사용자가 닫아 둔 요청(Hold·Remind)은 깨우지 않으며 무응답 카운터도 올리지 않는다.
    let wake = pinned
        && i.dismissal == Dismissal::No
        && i.now.saturating_sub(st.last_wake) >= WAKE_RETRY_SECS;
    if wake {
        st.last_wake = i.now;
        st.wakes_without_poll = st.wakes_without_poll.saturating_add(1);
    }
    out.resolve_dead = !ui_ok;
    if pinned || st.last_pinned == Some(true) || wake {
        st.last_pinned = Some(pinned);
        out.set_pinned = Some(pinned);
        out.wake = wake;
    }
    out
}

/// 감시 스레드를 시작한다(앱 setup 에서 1회 호출).
pub(crate) fn spawn_watchdog(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || watchdog(app));
}
