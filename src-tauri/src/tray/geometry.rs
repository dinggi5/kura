// 팝오버 멀티모니터 물리 픽셀 좌표·크기 계산 및 트레이 아이콘 옆 배치.
// 혼합 배율 멀티모니터 오차를 막기 위해 모니터·창 좌표는 모두 물리 픽셀 기준으로 계산한다.

use super::TRAY_ID;
use tauri::{AppHandle, Runtime, WebviewWindow};

/// 팝오버와 메뉴바 사이 여백(논리 px). 메뉴바 경계에 밀착한다.
#[cfg(any(not(windows), test))]
pub(super) const TRAY_GAP: f64 = 0.0;
/// 화면 가장자리 최소 여백(논리 px).
pub(super) const SCREEN_MARGIN: f64 = 8.0;

/// 창 기본 크기(논리 px) — tauri.conf.json 의 width/height 와 일치해야 한다.
/// 좁은 화면에서 축소한 뒤 넓은 화면으로 옮겼을 때 원래 크기로 복원하는 기준값이다.
pub(super) const WINDOW_W: f64 = 420.0;
pub(super) const WINDOW_H: f64 = 640.0;

/// 사각형(물리 px): x, y, 너비, 높이.
pub(super) type Rect4 = (f64, f64, f64, f64);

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

/// 메뉴바 기준 팝오버 좌상단 좌표를 계산한다(물리 px). Windows 작업 표시줄은 `taskbar`가 맡는다.
/// 가로는 트레이 아이콘 중앙, 세로는 작업 영역 상단(메뉴바 바로 아래)에 맞춘다.
/// 상태 아이템 프레임이 메뉴바보다 아래로 내려올 수 있어 트레이 하단 대신 작업 영역 상단을 기준으로 쓴다.
/// 트레이와 작업 영역을 모두 알 수 없으면 None 을 반환해 창을 이동하지 않는다.
#[cfg(any(not(windows), test))]
pub(super) fn popover_origin(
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
pub(super) fn fit_height(desired_h: f64, work_h: Option<f64>, margin: f64) -> f64 {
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
pub(super) fn target_size(cur: Option<(f64, f64)>, want: (f64, f64), grow: bool) -> (f64, f64) {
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

/// 메뉴바·독·작업 표시줄을 제외한 작업 영역(물리 px).
fn work_rect(m: &tauri::Monitor) -> Rect4 {
    let w = m.work_area();
    (
        w.position.x as f64,
        w.position.y as f64,
        w.size.width as f64,
        w.size.height as f64,
    )
}

/// 팝오버를 붙일 트레이와 그 화면(물리 px).
pub(super) struct Anchor {
    pub(super) tray: Option<Rect4>,
    pub(super) screen: Option<Rect4>,
    pub(super) work: Option<Rect4>,
    pub(super) scale: f64,
}

fn anchor<R: Runtime>(app: &AppHandle<R>) -> Anchor {
    let primary = app.primary_monitor().ok().flatten();
    let primary_scale = primary.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);

    let tray = app
        .tray_by_id(TRAY_ID)
        .and_then(|t| t.rect().ok().flatten())
        .map(|r| tray_rect_physical(r, primary_scale));

    // 트레이는 메뉴바·작업 표시줄 안에 있으므로 작업 영역이 아닌 모니터 전체 경계로 소속 화면을 찾는다.
    let monitor = tray
        .and_then(|(x, y, w, h)| monitor_containing(app, x + w / 2.0, y + h / 2.0))
        .or(primary);
    Anchor {
        tray,
        screen: monitor.as_ref().map(monitor_rect),
        work: monitor.as_ref().map(work_rect),
        scale: monitor
            .as_ref()
            .map(|m| m.scale_factor())
            .unwrap_or(primary_scale),
    }
}

/// 배율이 다른 화면으로 옮길 때 높이만 우연히 같을 수 있어 너비와 높이를 함께 비교한다.
pub(super) fn needs_resize(cur: Option<(f64, f64)>, target: (f64, f64)) -> bool {
    cur.is_none_or(|(w, h)| (w - target.0).abs() > 0.5 || (h - target.1).abs() > 0.5)
}

/// 팝오버를 트레이 아이콘 옆에 배치하고 필요 시 크기를 맞춘다.
pub(super) fn position_at_tray<R: Runtime>(app: &AppHandle<R>, win: &WebviewWindow<R>, grow: bool) {
    let anchor = anchor(app);
    // 논리 px 기준 상수에 대상 모니터 배율을 곱해 물리 크기를 계산한다.
    let want = (
        WINDOW_W * anchor.scale,
        fit_height(
            WINDOW_H * anchor.scale,
            anchor.work.map(|(_, _, _, wh)| wh),
            anchor.scale,
        ),
    );
    #[cfg(windows)]
    super::taskbar::apply(win, &anchor, want, grow);
    #[cfg(not(windows))]
    apply(win, &anchor, want, grow);
}

/// 메뉴바 아래에 맞춘 크기와 위치를 창에 적용한다.
#[cfg(not(windows))]
fn apply<R: Runtime>(win: &WebviewWindow<R>, anchor: &Anchor, want: (f64, f64), grow: bool) {
    let cur = win
        .outer_size()
        .ok()
        .map(|s| (s.width as f64, s.height as f64));
    let (win_w, win_h) = target_size(cur, want, grow);
    if needs_resize(cur, (win_w, win_h)) {
        let _ = win.set_size(tauri::PhysicalSize::new(win_w, win_h));
    }
    if let Some((x, y)) = popover_origin(
        anchor.tray,
        win_w,
        win_h,
        anchor.screen,
        anchor.work,
        anchor.scale,
    ) {
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }
}
