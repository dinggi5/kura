// 트레이 팝오버 좌표·크기 계산 및 승인 창 닫힘/재표시 판정 단위 테스트.

use super::geometry::{
    fit_height, popover_origin, target_size, Rect4, SCREEN_MARGIN, TRAY_GAP, WINDOW_H, WINDOW_W,
};
use super::popover::{dismissal, REMIND_SECS};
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
    assert_eq!(
        dismissal(Some("a"), None, "a", REMIND_SECS + 1),
        Dismissal::Hold
    );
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
        serde_json::from_str(include_str!("../../tauri.conf.json")).expect("tauri.conf.json 파싱");
    let win = conf["app"]["windows"]
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["label"] == "main"))
        .expect("main 창 설정이 있어야 한다");
    assert_eq!(win["width"].as_f64(), Some(WINDOW_W));
    assert_eq!(win["height"].as_f64(), Some(WINDOW_H));
}

// tauri.conf.json 의 additionalWatchFolders 경로가 실제로 존재하는지 검증한다.
#[test]
fn additional_watch_folders_exist() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).expect("tauri.conf.json 파싱");
    let folders = conf["build"]["additionalWatchFolders"]
        .as_array()
        .expect("additionalWatchFolders 배열이 있어야 한다");
    assert!(
        folders
            .iter()
            .any(|f| f.as_str() == Some("../packages/kura-shared")),
        "공유 크레이트(../packages/kura-shared)가 additionalWatchFolders에 있어야 한다"
    );
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for folder in folders {
        let rel = folder.as_str().expect("감시 경로 문자열");
        let full = manifest_dir.join(rel);
        assert!(
            full.is_dir(),
            "additionalWatchFolders 경로가 존재하지 않는다: {}",
            full.display()
        );
    }
}
