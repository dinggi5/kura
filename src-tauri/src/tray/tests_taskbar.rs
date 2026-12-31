// Windows 작업 표시줄 4방향·자동 숨김·배율별 팝오버 배치 단위 테스트.

use super::geometry::{fit_height, needs_resize, Rect4, SCREEN_MARGIN, WINDOW_H, WINDOW_W};
use super::taskbar::{outer_origin, popover_origin, taskbar_edge, Edge};

const W: f64 = WINDOW_W;
const H: f64 = WINDOW_H;
const PAD: f64 = SCREEN_MARGIN;
const SCREEN: Rect4 = (0.0, 0.0, 1920.0, 1080.0);
const BAR: f64 = 48.0;
const SIDE_BAR: f64 = 62.0;

const WORK_BOTTOM: Rect4 = (0.0, 0.0, 1920.0, 1080.0 - BAR);
const WORK_TOP: Rect4 = (0.0, BAR, 1920.0, 1080.0 - BAR);
const WORK_LEFT: Rect4 = (SIDE_BAR, 0.0, 1920.0 - SIDE_BAR, 1080.0);
const WORK_RIGHT: Rect4 = (0.0, 0.0, 1920.0 - SIDE_BAR, 1080.0);

fn origin(tray: Option<Rect4>, work: Rect4) -> (f64, f64) {
    popover_origin(tray, (W, H), SCREEN, work, 1.0)
}

fn assert_inside(at: (f64, f64), size: (f64, f64), work: Rect4) {
    let (wx, wy, ww, wh) = work;
    assert!(at.0 >= wx && at.1 >= wy, "{at:?} 가 작업 영역 밖이다");
    assert!(at.0 + size.0 <= wx + ww && at.1 + size.1 <= wy + wh, "{at:?} 가 작업 영역을 넘는다");
}

// 하단: 작업 표시줄 바로 위, 아이콘 가로 중앙.
#[test]
fn bottom_taskbar_opens_above_icon() {
    let tray = Some((1500.0, 1044.0, 24.0, 24.0));
    assert_eq!(taskbar_edge(tray, SCREEN, WORK_BOTTOM), Edge::Bottom);
    let (x, y) = origin(tray, WORK_BOTTOM);
    assert_eq!(x, 1512.0 - W / 2.0);
    assert_eq!(y + H + PAD, 1080.0 - BAR);
}

// 상단: 작업 표시줄 바로 아래, 아이콘 가로 중앙.
#[test]
fn top_taskbar_opens_below_icon() {
    let tray = Some((1500.0, 12.0, 24.0, 24.0));
    assert_eq!(taskbar_edge(tray, SCREEN, WORK_TOP), Edge::Top);
    let (x, y) = origin(tray, WORK_TOP);
    assert_eq!(x, 1512.0 - W / 2.0);
    assert_eq!(y, BAR + PAD);
}

// 좌측: 작업 표시줄 오른쪽 옆, 아이콘 세로 중앙.
#[test]
fn left_taskbar_opens_to_the_right() {
    let tray = Some((19.0, 600.0, 24.0, 24.0));
    assert_eq!(taskbar_edge(tray, SCREEN, WORK_LEFT), Edge::Left);
    let (x, y) = origin(tray, WORK_LEFT);
    assert_eq!(x, SIDE_BAR + PAD);
    assert_eq!(y, 612.0 - H / 2.0);
}

// 우측: 작업 표시줄 왼쪽 옆, 아이콘 세로 중앙.
#[test]
fn right_taskbar_opens_to_the_left() {
    let tray = Some((1877.0, 600.0, 24.0, 24.0));
    assert_eq!(taskbar_edge(tray, SCREEN, WORK_RIGHT), Edge::Right);
    let (x, y) = origin(tray, WORK_RIGHT);
    assert_eq!(x + W + PAD, 1920.0 - SIDE_BAR);
    assert_eq!(y, 612.0 - H / 2.0);
}

// 시계 옆(화면 구석) 아이콘이어도 네 방향 모두 작업 영역 안에 머문다.
#[test]
fn corner_icons_stay_inside_work_area() {
    for (tray, work) in [
        ((1890.0, 1044.0, 24.0, 24.0), WORK_BOTTOM),
        ((1890.0, 12.0, 24.0, 24.0), WORK_TOP),
        ((19.0, 1050.0, 24.0, 24.0), WORK_LEFT),
        ((1877.0, 1050.0, 24.0, 24.0), WORK_RIGHT),
    ] {
        assert_inside(origin(Some(tray), work), (W, H), work);
    }
    let (x, _) = origin(Some((1890.0, 1044.0, 24.0, 24.0)), WORK_BOTTOM);
    assert_eq!(x + W + PAD, 1920.0);
}

// 숨겨진 아이콘 펼침 창 안의 아이콘은 작업 영역 안에 있어도 작업 표시줄 변에 붙인다.
#[test]
fn overflow_flyout_uses_taskbar_edge() {
    let tray = Some((1600.0, 960.0, 32.0, 32.0));
    assert_eq!(taskbar_edge(tray, SCREEN, WORK_BOTTOM), Edge::Bottom);
    assert_eq!(origin(tray, WORK_BOTTOM).1 + H + PAD, 1080.0 - BAR);
    let side = Some((100.0, 900.0, 32.0, 32.0));
    assert_eq!(taskbar_edge(side, SCREEN, WORK_LEFT), Edge::Left);
}

// 자동 숨김이면 작업 영역이 화면 전체라 가까운 변으로 판정하고, 떠 있는 표시줄을 덮지 않는다.
#[test]
fn auto_hidden_taskbar_is_not_covered() {
    for (tray, edge) in [
        ((1500.0, 1044.0, 24.0, 24.0), Edge::Bottom),
        ((1500.0, 12.0, 24.0, 24.0), Edge::Top),
        ((19.0, 600.0, 24.0, 24.0), Edge::Left),
        ((1877.0, 600.0, 24.0, 24.0), Edge::Right),
    ] {
        assert_eq!(taskbar_edge(Some(tray), SCREEN, SCREEN), edge);
        let (x, y) = origin(Some(tray), SCREEN);
        assert_inside((x, y), (W, H), SCREEN);
        let (tx, ty, tw, th) = tray;
        let clear = match edge {
            Edge::Bottom => y + H <= ty,
            Edge::Top => y >= ty + th,
            Edge::Left => x >= tx + tw,
            Edge::Right => x + W <= tx,
        };
        assert!(clear, "{edge:?} 표시줄을 덮었다");
    }
}

// 화면 밖으로 접힌 표시줄의 아이콘 좌표가 와도 화면 안에 띄운다.
#[test]
fn slid_away_taskbar_keeps_popover_on_screen() {
    let tray = Some((1500.0, 1090.0, 24.0, 24.0));
    assert_eq!(taskbar_edge(tray, SCREEN, SCREEN), Edge::Bottom);
    assert_eq!(origin(tray, SCREEN).1 + H + PAD, 1080.0);
}

// 아이콘 위치를 모르면 시계 쪽 구석에 둔다.
#[test]
fn unknown_icon_falls_back_to_clock_corner() {
    assert_eq!(origin(None, WORK_BOTTOM), (1920.0 - W - PAD, 1080.0 - BAR - H - PAD));
    assert_eq!(origin(None, WORK_TOP), (1920.0 - W - PAD, BAR + PAD));
    assert_eq!(origin(None, WORK_LEFT), (SIDE_BAR + PAD, 1080.0 - H - PAD));
    assert_eq!(origin(None, WORK_RIGHT).0 + W + PAD, 1920.0 - SIDE_BAR);
}

// 주 모니터 왼쪽(음수 좌표)·150% 배율에서도 여백과 크기를 배율에 맞춘다.
#[test]
fn scaled_monitor_with_negative_origin() {
    let screen = (-2880.0, -200.0, 2880.0, 1800.0);
    let work = (-2880.0, -200.0, 2880.0, 1800.0 - 72.0);
    let size = (W * 1.5, H * 1.5);
    let tray = Some((-700.0, 1546.0, 36.0, 36.0));
    let (x, y) = popover_origin(tray, size, screen, work, 1.5);
    assert_eq!(x, -682.0 - size.0 / 2.0);
    assert_eq!(y + size.1 + PAD * 1.5, 1600.0 - 72.0);
    assert_inside((x, y), size, work);
}

// 낮은 화면에서는 줄인 높이로 승인 버튼까지 작업 영역 안에 들어간다.
#[test]
fn short_screen_fits_after_height_shrink() {
    let screen = (0.0, 0.0, 1366.0, 600.0);
    let work = (0.0, 0.0, 1366.0, 600.0 - BAR);
    let h = fit_height(H, Some(work.3), 1.0);
    let at = popover_origin(Some((1200.0, 564.0, 24.0, 24.0)), (W, h), screen, work, 1.0);
    assert_eq!(at.1, PAD);
    assert_inside(at, (W, h), work);
}

// 보이지 않는 테두리 두께만큼 바깥 창을 밀어 보이는 영역을 맞춘다.
#[test]
fn outer_origin_compensates_hidden_frame() {
    // 좌·우·하단 8px, 상단 1px.
    assert_eq!(outer_origin((100.0, 200.0), (436.0, 649.0), (420.0, 640.0)), (92.0, 199.0));
    // 상단 여백이 없는 경우와 테두리가 아예 없는 경우.
    assert_eq!(outer_origin((100.0, 200.0), (436.0, 648.0), (420.0, 640.0)), (92.0, 200.0));
    assert_eq!(outer_origin((100.0, 200.0), (420.0, 640.0), (420.0, 640.0)), (100.0, 200.0));
}

#[test]
fn needs_resize_compares_both_axes() {
    assert!(needs_resize(None, (W, H)));
    assert!(!needs_resize(Some((W, H)), (W, H)));
    assert!(needs_resize(Some((W * 1.5, H)), (W, H)));
    assert!(needs_resize(Some((W, H - 40.0)), (W, H)));
}
