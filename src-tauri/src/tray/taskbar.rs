// Windows 작업 표시줄(하단·상단·좌·우) 기준 팝오버 배치 — 트레이 아이콘 쪽 화면 안에 붙인다.
// 좌표는 모두 물리 픽셀이며, 계산은 순수 함수로 두고 창에 적용하는 일만 Windows 전용으로 분리한다.

use super::geometry::{Rect4, SCREEN_MARGIN};

/// 작업 표시줄이 붙은 화면 변.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

fn center((x, y, w, h): Rect4) -> (f64, f64) {
    (x + w / 2.0, y + h / 2.0)
}

/// 화면 네 변에서 작업 영역이 깎인 두께(하단·상단·좌·우).
fn insets((sx, sy, sw, sh): Rect4, (wx, wy, ww, wh): Rect4) -> [(Edge, f64); 4] {
    [
        (Edge::Bottom, (sy + sh) - (wy + wh)),
        (Edge::Top, wy - sy),
        (Edge::Left, wx - sx),
        (Edge::Right, (sx + sw) - (wx + ww)),
    ]
}

/// 값이 가장 큰 변. 같으면 앞선 변(하단 우선)을 고른다.
fn widest(sides: [(Edge, f64); 4]) -> (Edge, f64) {
    sides
        .into_iter()
        .reduce(|best, side| if side.1 > best.1 { side } else { best })
        .unwrap_or((Edge::Bottom, 0.0))
}

/// 작업 표시줄이 붙은 변을 판정한다.
/// 아이콘이 작업 영역 밖이면 그 방향이고, 안쪽(숨겨진 아이콘 펼침 창)이면 가장 많이 깎인 변이다.
/// 자동 숨김이라 깎인 변이 없으면 아이콘에서 가장 가까운 화면 변으로 본다.
pub(super) fn taskbar_edge(tray: Option<Rect4>, screen: Rect4, work: Rect4) -> Edge {
    let (wx, wy, ww, wh) = work;
    if let Some((cx, cy)) = tray.map(center) {
        if cy >= wy + wh {
            return Edge::Bottom;
        }
        if cy < wy {
            return Edge::Top;
        }
        if cx < wx {
            return Edge::Left;
        }
        if cx >= wx + ww {
            return Edge::Right;
        }
    }
    let (edge, inset) = widest(insets(screen, work));
    if inset > 0.0 {
        return edge;
    }
    let Some((cx, cy)) = tray.map(center) else {
        return Edge::Bottom;
    };
    let (sx, sy, sw, sh) = screen;
    // 거리를 음수로 넣어 가장 가까운 변이 최댓값이 되게 한다.
    widest([
        (Edge::Bottom, cy - (sy + sh)),
        (Edge::Top, sy - cy),
        (Edge::Left, sx - cx),
        (Edge::Right, cx - (sx + sw)),
    ])
    .0
}

/// 팝오버의 보이는 영역 좌상단(물리 px).
/// 작업 표시줄에 수직인 축은 안쪽 변에 붙이고, 나란한 축은 아이콘 중앙에 맞춘 뒤 작업 영역 안으로 제한한다.
/// 아이콘 위치를 모르면 시계 쪽 구석에 둔다.
pub(super) fn popover_origin(
    tray: Option<Rect4>,
    (win_w, win_h): (f64, f64),
    screen: Rect4,
    work: Rect4,
    scale: f64,
) -> (f64, f64) {
    let pad = SCREEN_MARGIN * scale;
    let (wx, wy, ww, wh) = work;
    let (right, bottom) = (wx + ww, wy + wh);
    let edge = taskbar_edge(tray, screen, work);
    let (cx, cy) = tray.map_or((right, bottom), center);

    // 자동 숨김 작업 표시줄은 작업 영역을 깎지 않으므로, 떠 있는 표시줄을 덮지 않게 아이콘 변을 경계로 쓴다.
    let floating = insets(screen, work)
        .iter()
        .any(|&(e, inset)| e == edge && inset <= 0.0);
    let icon = tray.filter(|_| floating);

    let (x, y) = match edge {
        Edge::Bottom => {
            let limit = icon.map_or(bottom, |(_, ty, _, _)| ty.min(bottom));
            (cx - win_w / 2.0, limit - pad - win_h)
        }
        Edge::Top => {
            let limit = icon.map_or(wy, |(_, ty, _, th)| (ty + th).max(wy));
            (cx - win_w / 2.0, limit + pad)
        }
        Edge::Left => {
            let limit = icon.map_or(wx, |(tx, _, tw, _)| (tx + tw).max(wx));
            (limit + pad, cy - win_h / 2.0)
        }
        Edge::Right => {
            let limit = icon.map_or(right, |(tx, _, _, _)| tx.min(right));
            (limit - pad - win_w, cy - win_h / 2.0)
        }
    };

    let (min_x, min_y) = (wx + pad, wy + pad);
    (
        x.clamp(min_x, (right - win_w - pad).max(min_x)),
        y.clamp(min_y, (bottom - win_h - pad).max(min_y)),
    )
}

/// 보이는 영역이 `origin`에 오도록 바깥 창 좌표를 구한다.
/// 테두리 없는 그림자 창은 좌·우·하단에 보이지 않는 크기 조절 테두리가 같은 두께로 붙는다.
pub(super) fn outer_origin(
    (x, y): (f64, f64),
    (outer_w, outer_h): (f64, f64),
    (inner_w, inner_h): (f64, f64),
) -> (f64, f64) {
    let side = ((outer_w - inner_w) / 2.0).max(0.0);
    let top = (outer_h - inner_h - side).max(0.0);
    (x - side, y - top)
}

/// 계산한 크기와 위치를 창에 적용한다.
#[cfg(windows)]
pub(super) fn apply<R: tauri::Runtime>(
    win: &tauri::WebviewWindow<R>,
    anchor: &super::geometry::Anchor,
    want: (f64, f64),
    grow: bool,
) {
    let (Some(screen), Some(work)) = (anchor.screen, anchor.work) else {
        return;
    };
    let size = |s: tauri::PhysicalSize<u32>| (s.width as f64, s.height as f64);
    let origin = |win_size| popover_origin(anchor.tray, win_size, screen, work, anchor.scale);
    let move_to = |(x, y): (f64, f64)| {
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    };

    // Windows는 배율이 다른 화면으로 넘어가는 순간 창 크기를 다시 계산하므로 먼저 옮긴 뒤 크기를 맞춘다.
    if win
        .scale_factor()
        .is_ok_and(|s| (s - anchor.scale).abs() > f64::EPSILON)
    {
        move_to(origin(want));
    }

    let cur = win.inner_size().ok().map(size);
    let target = super::geometry::target_size(cur, want, grow);
    if super::geometry::needs_resize(cur, target) {
        let _ = win.set_size(tauri::PhysicalSize::new(target.0, target.1));
    }

    let at = origin(target);
    move_to(match (win.outer_size(), win.inner_size()) {
        (Ok(outer), Ok(inner)) => outer_origin(at, size(outer), size(inner)),
        _ => at,
    });
}
