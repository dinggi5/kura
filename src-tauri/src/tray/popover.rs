// 팝오버 창 생명주기 — 표시·숨김·토글·blur 처리·항상 위 고정 및 승인 창 닫힘/재표시 판정.

use super::geometry::position_at_tray;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Runtime, Window};

/// blur 숨김 직후의 트레이 클릭을 닫기로 처리하는 유예 시간.
/// macOS 는 트레이 클릭 시 창 blur 가 먼저 발생하므로 이 유예가 없으면 닫힌 직후 다시 열린다.
const REOPEN_GUARD: Duration = Duration::from_millis(250);

/// 사용자가 닫아 둔 승인 창을 만료 직전에 한 번 되살리는 기준 시간(초).
/// MCP 승인 제한 시간(5분) 만료 전 비번을 입력할 여유를 남긴다.
pub(super) const REMIND_SECS: u64 = 60;

/// 팝오버 런타임 상태.
#[derive(Default)]
pub(crate) struct PopoverState {
    /// blur 로 자동 숨김된 시각 (REOPEN_GUARD 판단용).
    last_auto_hide: Mutex<Option<Instant>>,
    /// 사용자가 명시적으로 닫아 둔 승인 요청 id. 창이 다시 뜨면 초기화된다.
    dismissed: Mutex<Option<String>>,
    /// 만료 직전 이미 한 번 되살린 요청 id (중복 재표시 방지).
    reminded: Mutex<Option<String>>,
}

/// 사용자가 닫아 둔 요청인지 확인한다.
pub(crate) fn user_dismissed<R: Runtime>(app: &AppHandle<R>, req_id: &str) -> bool {
    app.state::<PopoverState>()
        .dismissed
        .lock()
        .map(|g| g.as_deref() == Some(req_id))
        .unwrap_or(false)
}

/// 닫아 둔 승인 창의 재표시 판정.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dismissal {
    /// 닫아 둔 요청이 아님.
    No,
    /// 닫아 둔 상태 유지.
    Hold,
    /// 만료 직전 1회 재표시.
    Remind,
}

/// 닫아 둔 요청의 남은 시간(`secs_left`)으로 재표시 여부를 판정한다.
/// 이미 만료(0초)된 요청은 유예 구간에 있더라도 승인이 불가하므로 되살리지 않는다.
pub(super) fn dismissal(
    dismissed: Option<&str>,
    reminded: Option<&str>,
    req_id: &str,
    secs_left: u64,
) -> Dismissal {
    if dismissed != Some(req_id) {
        return Dismissal::No;
    }
    if reminded == Some(req_id) || secs_left == 0 || secs_left > REMIND_SECS {
        return Dismissal::Hold;
    }
    Dismissal::Remind
}

/// 감시 스레드용 판정: `Remind` 이면 같은 잠금 구간에서 `reminded` 를 기록해 중복 재표시를 막는다.
pub(crate) fn dismissal_for<R: Runtime>(
    app: &AppHandle<R>,
    req_id: &str,
    secs_left: u64,
) -> Dismissal {
    let st = app.state::<PopoverState>();
    let (Ok(d), Ok(mut r)) = (st.dismissed.lock(), st.reminded.lock()) else {
        return Dismissal::No;
    };
    let verdict = dismissal(d.as_deref(), r.as_deref(), req_id, secs_left);
    if verdict == Dismissal::Remind {
        *r = Some(req_id.to_string());
    }
    verdict
}

/// 승인 대기 중인 요청 여부를 백엔드 상태에서 직접 파생한다.
/// 프론트의 비동기 raise/release 신호에 의존하면 도착 순서 역전으로 게이트가 고착될 수 있다.
fn is_held() -> bool {
    crate::ipc::visible_request().is_some()
}

/// "항상 위" 고정을 적용한다. 1초 폴링마다 캐시 없이 무조건 호출해
/// 비동기 이벤트 순서 역전이나 일시적 호출 실패 뒤에도 상태가 수렴하도록 한다.
pub(crate) fn set_pinned<R: Runtime>(app: &AppHandle<R>, pinned: bool) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_always_on_top(pinned);
    }
}

/// 대기 요청 유무에 맞춰 "항상 위" 고정을 동기화한다.
pub(crate) fn sync_always_on_top<R: Runtime>(app: &AppHandle<R>) {
    set_pinned(app, is_held());
}

/// 사용자가 명시적으로 창을 닫는다(트레이 토글·⌘W·Ctrl+W). 실제로 숨겼으면 true.
/// 승인 대기 중이면 해당 요청을 `dismissed` 로 기록해 감시 스레드가 즉시 다시 띄우지 않게 한다.
pub(crate) fn hide_by_user<R: Runtime>(app: &AppHandle<R>) -> bool {
    let Some(win) = app.get_webview_window("main") else {
        return false;
    };
    // 숨기기 전에 기록해 1초 감시 루프가 그 사이 창을 다시 깨우지 않게 한다.
    if let Some(req) = crate::ipc::visible_request() {
        if let Ok(mut g) = app.state::<PopoverState>().dismissed.lock() {
            *g = Some(req.id);
        }
    }
    win.hide().is_ok()
}

/// 팝오버를 트레이 옆에 띄우고 포커스를 준다.
pub(crate) fn show<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    // 이미 보이는 창은 크기를 키우지 않는다(입력 중 버튼 이동 방지).
    // macOS 에서 최소화된 창은 visible=true 로 보고되지만 화면에 없으므로 숨김으로 취급한다.
    let hidden = !win.is_visible().unwrap_or(true) || win.is_minimized().unwrap_or(false);
    position_at_tray(app, &win, hidden);
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
    // 창이 다시 표시됐으므로 닫아 둠 상태를 해제한다.
    if let Ok(mut g) = app.state::<PopoverState>().dismissed.lock() {
        *g = None;
    }
}

/// 트레이 아이콘 좌클릭 — 열려 있으면 닫고, 닫혀 있으면 연다.
pub(super) fn toggle<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };

    // blur 로 방금 숨긴 클릭이면 다시 열지 않는다.
    if let Ok(mut g) = app.state::<PopoverState>().last_auto_hide.lock() {
        if g.map(|t| t.elapsed() < REOPEN_GUARD).unwrap_or(false) {
            *g = None;
            return;
        }
        *g = None;
    }

    if win.is_visible().unwrap_or(false) {
        // 승인 대기 중에는 항상 위 상태라 트레이 클릭 시 blur 가 먼저 일어나도 바로 숨긴다.
        if is_held() {
            hide_by_user(app);
            return;
        }
        // 보이지만 뒤에 있으면 앞으로 가져온다.
        if crate::appwin::is_foreground(&win) {
            hide_by_user(app);
        } else {
            // 숨김 없이 앞으로 올릴 때도 현재 트레이 위치에 맞춰 재배치한다.
            position_at_tray(app, &win, false);
            let _ = win.set_focus();
        }
    } else {
        show(app);
    }
}

/// 창 포커스 상실 시 팝오버를 숨긴다. 승인 대기 중에는 유지한다.
pub(crate) fn on_blur<R: Runtime>(win: &Window<R>) {
    let app = win.app_handle();
    if is_held() {
        return;
    }
    // Windows는 창 안에서 포커스가 옮겨질 때도 이 이벤트를 보내므로, 창이 아직 앞에 있으면 닫지 않는다.
    #[cfg(windows)]
    if app
        .get_webview_window(win.label())
        .is_some_and(|w| crate::appwin::is_foreground(&w))
    {
        return;
    }
    // 실제로 숨겨졌을 때만 재열림 가드를 기록한다.
    if win.hide().is_ok() {
        if let Ok(mut g) = app.state::<PopoverState>().last_auto_hide.lock() {
            *g = Some(Instant::now());
        }
    }
}
