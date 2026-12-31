// 메뉴바(Windows는 작업 표시줄 알림 영역) 상주 — 트레이 아이콘 생성·우클릭 메뉴·잠금 상태 아이콘 갱신 및 팝오버 모듈 재노출.
//
// - 도크 아이콘을 유지해 트레이·도크 두 경로로 승인 팝업을 앞으로 불러올 수 있게 한다.
// - 팝오버 위치는 `geometry`에서 `TrayIcon::rect()`로 계산하고, 생명주기는 `popover`가 담당한다.

mod geometry;
mod popover;
#[cfg(any(windows, test))]
mod taskbar;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_taskbar;

pub(crate) use popover::{
    dismissal_for, hide_by_user, on_blur, set_pinned, show, sync_always_on_top, user_dismissed,
    Dismissal, PopoverState,
};

use crate::i18n::ts;
use popover::toggle;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Runtime,
};

/// 트레이 아이콘 id — rect() 조회와 아이콘 교체에 사용한다.
const TRAY_ID: &str = "kura";

// 메뉴바는 밝기에 맞춰 자동 반전되는 템플릿 이미지를, 작업 표시줄은 밝고 어두운 바탕에서 모두 보이는 컬러 이미지를 쓴다.
#[cfg(not(windows))]
const ICON_NORMAL: &[u8] = include_bytes!("../../icons/tray-normal.png");
#[cfg(not(windows))]
const ICON_LOCKED: &[u8] = include_bytes!("../../icons/tray-locked.png");
#[cfg(windows)]
const ICON_NORMAL: &[u8] = include_bytes!("../../icons/tray-normal-windows.png");
#[cfg(windows)]
const ICON_LOCKED: &[u8] = include_bytes!("../../icons/tray-locked-windows.png");
const ICON_IS_TEMPLATE: bool = cfg!(not(windows));

/// 긴급 잠금 상태를 트레이 아이콘과 툴팁에 반영한다.
pub(crate) fn refresh_icon<R: Runtime>(app: &AppHandle<R>) {
    let locked = crate::lock::is_locked();
    let bytes = if locked { ICON_LOCKED } else { ICON_NORMAL };
    let Ok(icon) = Image::from_bytes(bytes) else {
        return;
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        // 아이콘과 템플릿 지정을 한 번에 호출해 macOS 에서의 깜빡임을 방지한다.
        let _ = tray.set_icon_with_as_template(Some(icon), ICON_IS_TEMPLATE);
        let _ = tray.set_tooltip(Some(if locked {
            ts!("Kura — 긴급 잠금", "Kura — emergency lock")
        } else {
            "Kura"
        }));
    }
}

fn popover_label() -> &'static str {
    if cfg!(windows) {
        ts!("작업 표시줄로 열기", "Open in System Tray")
    } else {
        ts!("상태표시줄로 열기", "Open in Menu Bar")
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
    let popover_i = MenuItem::with_id(app, "popover", popover_label(), true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", ts!("종료", "Quit"), true, None::<&str>)?;
    Menu::with_items(app, &[&open_i, &popover_i, &quit_i])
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

/// 트레이 아이콘을 생성한다. 좌클릭은 팝오버 토글, 우클릭은 메뉴.
pub(crate) fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let menu = menu(app)?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_NORMAL)?)
        .icon_as_template(ICON_IS_TEMPLATE)
        .tooltip("Kura")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => crate::appwin::open(app),
            "popover" => show(app),
            "quit" if crate::finance::FINANCE_GATE.try_begin_exit().is_ok() => app.exit(0),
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
