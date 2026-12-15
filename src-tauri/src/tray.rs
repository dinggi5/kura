// 메뉴바 상주 — 트레이 아이콘 + 팝오버 창 제어.
//
// - 도크 아이콘을 유지해 트레이·도크 두 경로로 승인 팝업을 앞으로 불러올 수 있게 한다.
// - 팝오버 위치는 TrayIcon::rect() 로 직접 계산한다.
// - 승인 대기 중에는 blur 로 창을 숨기지 않는다(비번 입력 중 창이 사라지는 것 방지).
// - 트레이 클릭·Cmd+W 같은 명시적 닫기는 대기 중에도 허용하되, 만료 직전(REMIND_SECS) 한 번만 되살린다.

use crate::i18n::ts;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, Runtime, WebviewWindow, Window,
};

/// 트레이 아이콘 id — rect() 조회와 아이콘 교체에 사용한다.
const TRAY_ID: &str = "kura";

/// 팝오버와 메뉴바 사이 여백(논리 px). 메뉴바 경계에 밀착한다.
const TRAY_GAP: f64 = 0.0;
/// 화면 가장자리 최소 여백(논리 px).
const SCREEN_MARGIN: f64 = 8.0;

/// 창 기본 크기(논리 px) — tauri.conf.json 의 width/height 와 일치해야 한다.
/// 좁은 화면에서 축소한 뒤 넓은 화면으로 옮겼을 때 원래 크기로 복원하는 기준값이다.
const WINDOW_W: f64 = 420.0;
const WINDOW_H: f64 = 640.0;

/// blur 숨김 직후의 트레이 클릭을 닫기로 처리하는 유예 시간.
/// macOS 는 트레이 클릭 시 창 blur 가 먼저 발생하므로 이 유예가 없으면 닫힌 직후 다시 열린다.
const REOPEN_GUARD: Duration = Duration::from_millis(250);

const ICON_NORMAL: &[u8] = include_bytes!("../icons/tray-normal.png");
const ICON_LOCKED: &[u8] = include_bytes!("../icons/tray-locked.png");

/// 사용자가 닫아 둔 승인 창을 만료 직전에 한 번 되살리는 기준 시간(초).
/// MCP 승인 제한 시간(5분) 만료 전 비번을 입력할 여유를 남긴다.
pub(crate) const REMIND_SECS: u64 = 60;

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
pub(crate) fn dismissal(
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
    crate::ipc::has_pending()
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

/// 사용자가 명시적으로 창을 닫는다(트레이 토글·Cmd+W). 실제로 숨겼으면 true.
/// 승인 대기 중이면 해당 요청을 `dismissed` 로 기록해 감시 스레드가 즉시 다시 띄우지 않게 한다.
pub(crate) fn hide_by_user<R: Runtime>(app: &AppHandle<R>) -> bool {
    let Some(win) = app.get_webview_window("main") else {
        return false;
    };
    // 숨기기 전에 기록해 1초 감시 루프가 그 사이 창을 다시 깨우지 않게 한다.
    if let Some(req) = crate::ipc::live_request() {
        if let Ok(mut g) = app.state::<PopoverState>().dismissed.lock() {
            *g = Some(req.id);
        }
    }
    win.hide().is_ok()
}

// --- 좌표 ---
// 혼합 배율 멀티모니터 오차를 막기 위해 모니터·창 좌표는 모두 물리 픽셀 기준으로 계산한다.

/// 사각형(물리 px): x, y, 너비, 높이.
type Rect4 = (f64, f64, f64, f64);

fn tray_rect_physical(r: tauri::Rect, fallback_scale: f64) -> Rect4 {
    // macOS 의 tray-icon 은 물리 좌표를 반환한다. Logical 인 경우에만 주 모니터 배율로 변환한다.
    let (x, y) = match r.position {
        tauri::Position::Physical(v) => (v.x as f64, v.y as f64),
        tauri::Position::Logical(v) => (v.x * fallback_scale, v.y * fallback_scale),
    };
    let (w, h) = match r.size {
        tauri::Size::Physical(v) => (v.width as f64, v.height as f64),
        tauri::Size::Logical(v) => (v.width * fallback_scale, v.height * fallback_scale),
    };
    (x, y, w, h)
}

/// 팝오버 좌상단 좌표를 계산한다(물리 px).
/// 가로는 트레이 아이콘 중앙, 세로는 작업 영역 상단(메뉴바 바로 아래)에 맞춘다.
/// 상태 아이템 프레임이 메뉴바보다 아래로 내려올 수 있어 트레이 하단 대신 작업 영역 상단을 기준으로 쓴다.
/// 트레이와 작업 영역을 모두 알 수 없으면 None 을 반환해 창을 이동하지 않는다.
fn popover_origin(
    tray: Option<Rect4>,
    win_w: f64,
    win_h: f64,
    screen: Option<Rect4>,
    work: Option<Rect4>,
    margin: f64,
) -> Option<(f64, f64)> {
    let gap = TRAY_GAP * margin;
    let pad = SCREEN_MARGIN * margin;

    let (x, y) = match (tray, work) {
        (Some((tx, _, tw, _)), Some((_, wy, _, _))) => (tx + tw / 2.0 - win_w / 2.0, wy + gap),
        (Some((tx, ty, tw, th)), None) => (tx + tw / 2.0 - win_w / 2.0, ty + th + gap),
        (None, Some((wx, wy, ww, _))) => (wx + ww - win_w - pad, wy + gap),
        (None, None) => return None,
    };

    // 가로는 모니터 전체 기준으로 제한한다(좌우 독 폭만큼 팝오버가 아이콘에서 밀리는 것 방지).
    let x = match screen.or(work) {
        Some((sx, _, sw, _)) => {
            let min_x = sx + pad;
            x.clamp(min_x, (sx + sw - win_w - pad).max(min_x))
        }
        None => x,
    };

    // 세로는 작업 영역 기준으로 제한해 메뉴바 침범과 독 아래 잘림을 막는다.
    let y = match work {
        Some((_, wy, _, wh)) => {
            let min_y = wy;
            y.clamp(min_y, (wy + wh - win_h - pad).max(min_y))
        }
        None => y,
    };

    Some((x, y))
}

/// 작업 영역에 들어가도록 창 높이를 조정한다(물리 px).
/// 하단 승인/거부 버튼이 잘리지 않도록 최소 높이 하한 없이 작업 영역 안에 맞춘다(내부 스크롤 지원).
fn fit_height(desired_h: f64, work_h: Option<f64>, margin: f64) -> f64 {
    let Some(wh) = work_h else {
        return desired_h;
    };
    let room = wh - SCREEN_MARGIN * margin * 2.0;
    if room <= 0.0 {
        return desired_h;
    }
    desired_h.min(room)
}

/// 적용할 창 크기를 계산한다(물리 px).
/// 숨김 상태에서 열 때(`grow = true`)는 기본 크기로 복원하고, 이미 보이는 창은 입력 중 버튼이
/// 움직이지 않도록 축소(또는 다른 배율 화면으로 이동 시 과대 크기 축소)만 허용한다.
fn target_size(cur: Option<(f64, f64)>, want: (f64, f64), grow: bool) -> (f64, f64) {
    match cur {
        Some((cw, ch)) if !grow => (cw.min(want.0), ch.min(want.1)),
        _ => want,
    }
}

/// 지정한 물리 좌표를 포함하는 모니터를 찾는다(트레이가 속한 화면 기준으로 클램프).
fn monitor_containing<R: Runtime>(app: &AppHandle<R>, x: f64, y: f64) -> Option<tauri::Monitor> {
    app.available_monitors().ok()?.into_iter().find(|m| {
        let p = m.position();
        let s = m.size();
        x >= p.x as f64
            && x < p.x as f64 + s.width as f64
            && y >= p.y as f64
            && y < p.y as f64 + s.height as f64
    })
}

/// 모니터 전체 경계(물리 px).
fn monitor_rect(m: &tauri::Monitor) -> Rect4 {
    let p = m.position();
    let s = m.size();
    (p.x as f64, p.y as f64, s.width as f64, s.height as f64)
}

/// 메뉴바·독을 제외한 작업 영역(macOS visibleFrame, 물리 px).
fn work_rect(m: &tauri::Monitor) -> Rect4 {
    let w = m.work_area();
    (
        w.position.x as f64,
        w.position.y as f64,
        w.size.width as f64,
        w.size.height as f64,
    )
}

/// 팝오버를 트레이 아이콘 아래에 배치하고 필요 시 크기를 맞춘다.
fn position_at_tray<R: Runtime>(app: &AppHandle<R>, win: &WebviewWindow<R>, grow: bool) {
    let primary = app.primary_monitor().ok().flatten();
    let primary_scale = primary.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);

    let tray = app
        .tray_by_id(TRAY_ID)
        .and_then(|t| t.rect().ok().flatten())
        .map(|r| tray_rect_physical(r, primary_scale));

    // 트레이는 메뉴바 안에 있으므로 작업 영역이 아닌 모니터 전체 경계로 소속 화면을 찾는다.
    let screen_monitor = tray
        .and_then(|(x, y, w, h)| monitor_containing(app, x + w / 2.0, y + h / 2.0))
        .or(primary);
    let scale = screen_monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .unwrap_or(primary_scale);
    let work = screen_monitor.as_ref().map(work_rect);
    let screen = screen_monitor.as_ref().map(monitor_rect);

    // 논리 px 기준 상수에 대상 모니터 배율을 곱해 물리 크기를 계산한다.
    let want = (
        WINDOW_W * scale,
        fit_height(WINDOW_H * scale, work.map(|(_, _, _, wh)| wh), scale),
    );
    let cur = win
        .outer_size()
        .ok()
        .map(|s| (s.width as f64, s.height as f64));
    let (win_w, win_h) = target_size(cur, want, grow);

    // 배율이 다른 화면으로 옮길 때 높이만 우연히 같을 수 있어 너비와 높이를 함께 비교한다.
    let needs_resize = match cur {
        Some((cw, ch)) => (cw - win_w).abs() > 0.5 || (ch - win_h).abs() > 0.5,
        None => true,
    };
    if needs_resize {
        let _ = win.set_size(tauri::PhysicalSize::new(win_w, win_h));
    }

    if let Some((x, y)) = popover_origin(tray, win_w, win_h, screen, work, scale) {
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

/// 팝오버를 트레이 아래에 띄우고 포커스를 준다.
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
fn toggle<R: Runtime>(app: &AppHandle<R>) {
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
        if win.is_focused().unwrap_or(false) {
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
    // 실제로 숨겨졌을 때만 재열림 가드를 기록한다.
    if win.hide().is_ok() {
        if let Ok(mut g) = app.state::<PopoverState>().last_auto_hide.lock() {
            *g = Some(Instant::now());
        }
    }
}

/// 긴급 잠금 상태를 트레이 아이콘과 툴팁에 반영한다.
pub(crate) fn refresh_icon<R: Runtime>(app: &AppHandle<R>) {
    let locked = crate::lock::read_lock();
    let bytes = if locked { ICON_LOCKED } else { ICON_NORMAL };
    let Ok(icon) = Image::from_bytes(bytes) else {
        return;
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        // 아이콘과 템플릿 지정을 한 번에 호출해 macOS 에서의 깜빡임을 방지한다.
        let _ = tray.set_icon_with_as_template(Some(icon), true);
        let _ = tray.set_tooltip(Some(if locked {
            ts!("Kura — 긴급 잠금", "Kura — emergency lock")
        } else {
            "Kura"
        }));
    }
}

/// 트레이 우클릭 메뉴를 생성한다(언어 변경 시 재생성).
fn menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let open_i = MenuItem::with_id(
        app,
        "open",
        ts!("Kura 열기", "Open Kura"),
        true,
        None::<&str>,
    )?;
    let window_i = MenuItem::with_id(
        app,
        "window",
        ts!("창으로 열기", "Open in Window"),
        true,
        None::<&str>,
    )?;
    let quit_i = MenuItem::with_id(app, "quit", ts!("종료", "Quit"), true, None::<&str>)?;
    Menu::with_items(app, &[&open_i, &window_i, &quit_i])
}

/// 언어 변경 후 트레이 메뉴와 툴팁을 갱신한다.
pub(crate) fn retitle<R: Runtime>(app: &AppHandle<R>) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(m) = menu(app) {
            let _ = tray.set_menu(Some(m));
        }
    }
    refresh_icon(app);
}

/// 메뉴바 트레이 아이콘을 생성한다. 좌클릭은 팝오버 토글, 우클릭은 메뉴.
pub(crate) fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let menu = menu(app)?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_NORMAL)?)
        .icon_as_template(true)
        .tooltip("Kura")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app),
            "window" => crate::appwin::open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle(tray.app_handle());
            }
        })
        .build(app)?;

    // 시작 시 저장된 잠금 상태를 아이콘에 반영한다.
    refresh_icon(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = WINDOW_W;
    const H: f64 = WINDOW_H;
    /// 메뉴바(24px)를 제외한 1x 작업 영역.
    const WORK: Option<Rect4> = Some((0.0, 24.0, 1440.0, 876.0));
    /// 1x 모니터 전체 경계.
    const SCREEN: Option<Rect4> = Some((0.0, 0.0, 1440.0, 900.0));

    fn origin(tray: Option<Rect4>) -> (f64, f64) {
        popover_origin(tray, W, H, SCREEN, WORK, 1.0).expect("작업 영역을 아는 한 위치가 나온다")
    }

    // --- 닫아 둔 승인 창 ---

    // 닫아 둔 요청이 아닌 경우 기본 규칙을 따른다.
    #[test]
    fn dismissal_ignores_other_requests() {
        assert_eq!(dismissal(None, None, "b", 200), Dismissal::No);
        assert_eq!(dismissal(Some("a"), None, "b", 200), Dismissal::No);
        assert_eq!(dismissal(None, Some("b"), "b", 30), Dismissal::No);
    }

    // 만료 여유가 남은 동안에는 닫아 둔 상태를 유지한다.
    #[test]
    fn dismissed_holds_until_deadline_nears() {
        assert_eq!(dismissal(Some("a"), None, "a", 299), Dismissal::Hold);
        assert_eq!(dismissal(Some("a"), None, "a", REMIND_SECS + 1), Dismissal::Hold);
    }

    // 만료 REMIND_SECS 이내에 한 번만 되살린다(상수 드리프트 방지를 위해 리터럴 사용).
    #[test]
    fn dismissed_reminds_once_near_deadline() {
        assert_eq!(dismissal(Some("a"), None, "a", 60), Dismissal::Remind);
        assert_eq!(dismissal(Some("a"), None, "a", 1), Dismissal::Remind);
        assert_eq!(dismissal(Some("a"), Some("a"), "a", 30), Dismissal::Hold);
    }

    // 이미 만료(0초)된 요청은 되살리지 않는다.
    #[test]
    fn dismissed_expired_is_not_revived() {
        assert_eq!(dismissal(Some("a"), None, "a", 0), Dismissal::Hold);
    }

    // 가로는 트레이 중앙, 세로는 메뉴바 경계(간격 0)에 밀착한다.
    #[test]
    fn sits_flush_under_menubar() {
        let (x, y) = origin(Some((700.0, 0.0, 24.0, 24.0)));
        assert_eq!(x, 700.0 + 12.0 - W / 2.0);
        assert_eq!(y, 24.0, "메뉴바 경계에 딱 붙어야 한다(간격 0)");
    }

    // 상태 아이템 프레임이 메뉴바보다 길어도 작업 영역 상단에 맞춘다.
    #[test]
    fn anchors_to_menubar_not_tray_bottom() {
        let (_, y) = origin(Some((700.0, 0.0, 24.0, 40.0)));
        assert_eq!(y, 24.0);
    }

    // 화면 오른쪽 끝을 넘지 않는다.
    #[test]
    fn clamps_to_right_edge() {
        let (x, _) = origin(Some((1420.0, 0.0, 20.0, 24.0)));
        assert_eq!(x, 1440.0 - W - SCREEN_MARGIN);
    }

    // 화면 왼쪽 끝을 넘지 않는다.
    #[test]
    fn clamps_to_left_edge() {
        let (x, _) = origin(Some((0.0, 0.0, 20.0, 24.0)));
        assert_eq!(x, SCREEN_MARGIN);
    }

    // 측면 독이 있어도 가로는 모니터 전체 기준으로 제한해 아이콘 정렬을 유지한다.
    #[test]
    fn side_dock_does_not_pull_popover_off_icon() {
        // 우측 100px 독이 있을 때 작업 영역 한계(912)보다 오른쪽인 아이콘 중앙(950)을 유지.
        let work_with_side_dock = Some((0.0, 24.0, 1340.0, 876.0));
        let (x, _) = popover_origin(
            Some((1148.0, 0.0, 24.0, 24.0)),
            W,
            H,
            SCREEN,
            work_with_side_dock,
            1.0,
        )
        .unwrap();
        assert_eq!(x, 950.0, "아이콘 중앙(950)을 유지해야 한다");
        assert!(
            x > 1340.0 - W - SCREEN_MARGIN,
            "작업영역 클램프였다면 912 로 밀렸다"
        );
    }

    // 트레이 위치가 없으면 작업 영역 오른쪽 위에 배치한다.
    #[test]
    fn falls_back_to_top_right() {
        let (x, y) = origin(None);
        assert_eq!(x, 1440.0 - W - SCREEN_MARGIN);
        assert_eq!(y, 24.0);
    }

    // 세로는 작업 영역(독 위) 안에 머문다.
    #[test]
    fn clamps_above_dock() {
        let (_, y) = origin(Some((700.0, 0.0, 24.0, 24.0)));
        assert!(y + H <= 24.0 + 876.0, "창 아래가 작업 영역 안이어야 한다");
    }

    // 작업 영역이 없으면 트레이 하단으로 폴백한다.
    #[test]
    fn no_work_area_falls_back_to_tray_bottom() {
        let (x, y) = popover_origin(Some((700.0, 0.0, 24.0, 24.0)), W, H, None, None, 1.0).unwrap();
        assert_eq!(x, 700.0 + 12.0 - W / 2.0);
        assert_eq!(y, 24.0 + TRAY_GAP);
    }

    // 트레이와 화면 정보가 모두 없으면 이동하지 않는다.
    #[test]
    fn unknown_tray_and_screen_does_not_move() {
        assert!(popover_origin(None, W, H, None, None, 1.0).is_none());
    }

    // 레티나(2x) 물리 좌표에서 중앙 정렬과 클램프가 맞는다.
    #[test]
    fn scales_with_display() {
        let screen = Some((0.0, 0.0, 2880.0, 1800.0));
        let work = Some((0.0, 48.0, 2880.0, 1752.0));
        let (x, y) = popover_origin(
            Some((1400.0, 0.0, 48.0, 48.0)),
            W * 2.0,
            H * 2.0,
            screen,
            work,
            2.0,
        )
        .unwrap();
        assert_eq!(y, 48.0, "레티나에서도 메뉴바에 딱 붙는다");
        assert_eq!(x, 1400.0 + 24.0 - W);
    }

    // --- 창 높이 맞추기 ---

    // 작업 영역이 충분하면 기본 높이를 유지한다.
    #[test]
    fn keeps_default_height_when_it_fits() {
        assert_eq!(fit_height(H, Some(876.0), 1.0), H);
    }

    // 작업 영역이 좁으면 하단 버튼이 잘리지 않도록 높이를 축소한다.
    #[test]
    fn shrinks_to_fit_short_work_area() {
        let h = fit_height(H, Some(500.0), 1.0);
        assert_eq!(h, 500.0 - SCREEN_MARGIN * 2.0);
        assert!(h < H && h + SCREEN_MARGIN * 2.0 <= 500.0);
    }

    // 여백을 뺀 가용 높이가 양수이면 어떤 작업 영역에도 창 전체가 들어간다.
    #[test]
    fn fits_inside_any_usable_work_area() {
        for wh in [
            SCREEN_MARGIN * 2.0 + 1.0,
            300.0_f64,
            500.0,
            660.0,
            876.0,
            1200.0,
        ] {
            let work = Some((0.0, 24.0, 1440.0, wh));
            let h = fit_height(H, Some(wh), 1.0);
            let (_, y) =
                popover_origin(Some((700.0, 0.0, 24.0, 24.0)), W, h, SCREEN, work, 1.0).unwrap();
            assert!(y >= 24.0, "메뉴바를 침범하면 안 된다 (wh={wh})");
            assert!(
                y + h <= 24.0 + wh,
                "창 아래가 작업 영역을 넘으면 안 된다 (wh={wh})"
            );
        }
    }

    // 작업 영역이 없으면 기본 높이를 유지한다.
    #[test]
    fn unknown_work_area_keeps_desired_height() {
        assert_eq!(fit_height(H, None, 1.0), H);
    }

    // 레티나 물리 좌표에서도 작업 영역 안에 들어간다.
    #[test]
    fn fits_height_on_retina() {
        assert_eq!(
            fit_height(H * 2.0, Some(1000.0), 2.0),
            1000.0 - SCREEN_MARGIN * 2.0 * 2.0
        );
        let work = Some((0.0, 48.0, 2880.0, 1000.0));
        let h = fit_height(H * 2.0, Some(1000.0), 2.0);
        let (_, y) =
            popover_origin(Some((1400.0, 0.0, 48.0, 48.0)), W * 2.0, h, None, work, 2.0).unwrap();
        assert!(y >= 48.0 && y + h <= 48.0 + 1000.0);
    }

    // 가용 높이가 0 이하인 비정상 입력에서는 기존 높이를 유지한다.
    #[test]
    fn absurd_work_area_leaves_size_alone() {
        assert_eq!(fit_height(H, Some(SCREEN_MARGIN * 2.0), 1.0), H);
        assert_eq!(fit_height(H, Some(0.0), 1.0), H);
    }

    // 숨김 상태에서 열 때는 기본 크기로 복원한다.
    #[test]
    fn hidden_window_restores_design_size() {
        assert_eq!(target_size(Some((300.0, 500.0)), (W, H), true), (W, H));
        assert_eq!(target_size(None, (W, H), true), (W, H));
    }

    // 이미 보이는 창은 입력 중 흔들림 방지를 위해 축마다 확대하지 않는다.
    #[test]
    fn visible_window_is_never_grown() {
        assert_eq!(target_size(Some((W, 500.0)), (W, H), false), (W, 500.0));
        assert_eq!(target_size(None, (W, H), false), (W, H));
        assert_eq!(target_size(Some((300.0, H)), (W, H), false), (300.0, H));
    }

    // 배율이 낮은 화면으로 옮긴 보이는 창은 과대한 너비·높이를 축소한다.
    #[test]
    fn visible_window_shrinks_stale_scaled_width() {
        assert_eq!(target_size(Some((W * 2.0, H * 2.0)), (W, H), false), (W, H));
    }

    // 보이는 창이라도 작업 영역보다 크면 축소한다.
    #[test]
    fn visible_window_still_shrinks_when_too_tall() {
        let want = (W, 400.0);
        assert_eq!(target_size(Some((W, H)), want, false), (W, 400.0));
    }

    // WINDOW_W/H 가 tauri.conf.json 의 main 창 크기와 일치하는지 검증한다.
    #[test]
    fn window_size_matches_tauri_conf() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json 파싱");
        let win = conf["app"]["windows"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["label"] == "main"))
            .expect("main 창 설정이 있어야 한다");
        assert_eq!(win["width"].as_f64(), Some(WINDOW_W));
        assert_eq!(win["height"].as_f64(), Some(WINDOW_H));
    }
}
