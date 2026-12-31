// 별도 앱 창(`window`) 관리 — 메뉴바 팝오버(`main`)와 역할을 분리한다.
// AI 요청 승인·자율 승인 처리는 항상 팝오버가 전담해 이중 승인을 막고,
// 별도 창은 조회·설정·수동 송금에 쓰며 닫을 때 숨기지 않고 파괴한다.

use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// 창 라벨(capabilities/default.json의 windows 목록과 일치해야 한다).
pub(crate) const LABEL: &str = "window";

/// 로그인 시 자동 시작(LaunchAgent)으로 실행됐음을 알리는 인자.
pub(crate) const BACKGROUND_ARG: &str = "--background";

/// 앱 기동 직후 기본 큰 창을 자동으로 열지 판정한다.
/// 사용자가 앱 아이콘을 직접 열었거나 초기 지갑 설정이 필요하면 큰 창을 바로 연다.
pub(crate) fn should_open_on_start(background_launch: bool, needs_setup: bool) -> bool {
    !background_launch || needs_setup
}

// 80px 레일 + 좌측 40px 여백 + 600px 홈 본문 + 우측 380px 황금비 여백(≈ 600 / φ) · 전 화면 px-10 일치.
const OPEN_W: f64 = 1100.0;
const OPEN_H: f64 = 760.0;
const MIN_W: f64 = 480.0;
const MIN_H: f64 = 560.0;
// 최소 폭은 팝오버(420px)보다 넓어야 한다.
const _: () = assert!(MIN_W > 420.0 && OPEN_W >= MIN_W && OPEN_H >= MIN_H);

/// 창을 연다. 이미 있으면 앞으로 가져온다.
pub(crate) fn open<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // Windows의 WebView2는 이벤트·동기 커맨드 안에서 창을 만들면 교착하므로 별도 스레드에서 만든다.
    #[cfg(windows)]
    {
        let app = app.clone();
        std::thread::spawn(move || create(&app));
    }
    #[cfg(not(windows))]
    create(app);
}

fn create<R: Runtime>(app: &AppHandle<R>) {
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title("Kura")
        .inner_size(OPEN_W, OPEN_H)
        .min_inner_size(MIN_W, MIN_H)
        .resizable(true)
        .center();
    // macOS는 오버레이 제목 표시줄로 신호등만 남기고 상단 끌기 영역은 프론트엔드가 제공한다.
    // 그 밖의 OS는 네이티브 제목 표시줄을 그대로 쓴다.
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    let built = builder.build();
    match built {
        Ok(w) => {
            let _ = w.set_focus();
        }
        Err(e) => eprintln!("[kura] 창을 못 열었습니다: {e}"),
    }
}

/// 창이 실제로 맨 앞에서 입력을 받는지 확인한다.
/// Windows는 입력 포커스를 웹뷰 자식 창이 가져 최상위 창의 `is_focused`가 거짓이므로 전경 창으로 판정한다.
#[cfg(windows)]
pub(crate) fn is_foreground<R: Runtime>(win: &WebviewWindow<R>) -> bool {
    // SAFETY: 인자 없이 현재 전경 창 핸들만 읽는다.
    let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    !front.is_null() && win.hwnd().is_ok_and(|h| h.0 == front)
}

#[cfg(not(windows))]
pub(crate) fn is_foreground<R: Runtime>(win: &WebviewWindow<R>) -> bool {
    win.is_focused().unwrap_or(false)
}

/// 앱 창 중 하나라도 포커스를 갖고 있는지 확인한다(창 간 이동을 자리비움으로 오판하지 않기 위함).
pub(crate) fn any_focused<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.webview_windows()
        .values()
        .any(is_foreground)
}

pub(crate) fn close_blocked() -> bool {
    crate::finance::FINANCE_GATE.is_busy()
}

/// 별도 앱 창을 연다.
#[tauri::command]
pub(crate) fn open_app_window(app: AppHandle) {
    open(&app);
}

/// 대기 중인 결제 요청을 팝오버로 띄운다.
/// 사용자의 명시적 요청이므로 닫아 둠 표시를 무시하고 표시한다.
#[tauri::command]
pub(crate) fn show_approval(app: AppHandle) {
    if crate::ipc::visible_request().is_none() {
        return;
    }
    crate::tray::set_pinned(&app, true);
    crate::tray::show(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_open_on_start_rules() {
        assert!(should_open_on_start(false, false));
        assert!(should_open_on_start(false, true));
        assert!(should_open_on_start(true, true));
        assert!(!should_open_on_start(true, false));
    }

    // 창 라벨과 끌기 권한이 capabilities/default.json에 등록돼 있는지 검증한다.
    #[test]
    fn label_is_in_capabilities() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json"))
                .expect("capabilities 파싱");
        let wins = cap["windows"].as_array().expect("windows 목록");
        assert!(
            wins.iter().any(|w| w == LABEL),
            "capabilities 에 {LABEL} 가 없다"
        );
        assert!(wins.iter().any(|w| w == "main"), "팝오버 권한이 빠졌다");
        let perms = cap["permissions"].as_array().expect("permissions");
        assert!(
            perms
                .iter()
                .any(|p| p == "core:window:allow-start-dragging"),
            "제목 막대를 숨겼으니 끌기 권한이 있어야 창을 옮길 수 있다"
        );
    }
}
