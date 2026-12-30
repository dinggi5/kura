use crate::finance::{FinanceGate, FINANCE_GATE};
use tauri::{AppHandle, Runtime};

pub(crate) fn decide_terminate(gate: &FinanceGate) -> bool {
    gate.is_restarting() || gate.try_begin_exit().is_ok()
}

pub(crate) fn handle_quit<R: Runtime>(app: &AppHandle<R>) {
    if decide_terminate(&FINANCE_GATE) {
        app.exit(0);
    }
}

pub(crate) fn try_begin_user_quit(gate: &FinanceGate) -> Result<(), String> {
    gate.try_begin_exit().map_err(|e| e.user_message())
}

/// 설정 화면의 «Kura 종료» 버튼에서 호출한다. 진행 중인 금융·설치·재시작 작업이 있으면 사유를 돌려주고 종료를 막는다.
#[tauri::command]
pub(crate) fn quit_app(app: AppHandle) -> Result<(), String> {
    try_begin_user_quit(&FINANCE_GATE)?;
    app.exit(0);
    Ok(())
}

#[cfg(target_os = "macos")]
fn set_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    use crate::i18n::ts;
    use tauri::menu::{
        MenuBuilder, MenuItem, PredefinedMenuItem, SubmenuBuilder, WINDOW_SUBMENU_ID,
    };

    let quit = MenuItem::with_id(
        app,
        "app_quit",
        ts!("Kura 종료", "Quit Kura"),
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    let about = PredefinedMenuItem::about(app, Some(ts!("Kura에 관하여", "About Kura")), None)?;
    let kura = SubmenuBuilder::new(app, "Kura")
        .item(&about)
        .separator()
        .services_with_text(ts!("서비스", "Services"))
        .separator()
        .hide_with_text(ts!("Kura 가리기", "Hide Kura"))
        .hide_others_with_text(ts!("기타 가리기", "Hide Others"))
        .show_all_with_text(ts!("모두 보기", "Show All"))
        .separator()
        .item(&quit)
        .build()?;
    let edit = SubmenuBuilder::new(app, ts!("편집", "Edit"))
        .undo_with_text(ts!("실행 취소", "Undo"))
        .redo_with_text(ts!("실행 복귀", "Redo"))
        .separator()
        .cut_with_text(ts!("오려두기", "Cut"))
        .copy_with_text(ts!("복사하기", "Copy"))
        .paste_with_text(ts!("붙여넣기", "Paste"))
        .select_all_with_text(ts!("모두 선택", "Select All"))
        .build()?;
    let view = SubmenuBuilder::new(app, ts!("보기", "View"))
        .fullscreen_with_text(ts!("전체 화면 시작", "Enter Full Screen"))
        .build()?;
    let window = SubmenuBuilder::with_id(app, WINDOW_SUBMENU_ID, ts!("윈도우", "Window"))
        .minimize_with_text(ts!("최소화", "Minimize"))
        .maximize_with_text(ts!("확대/축소", "Zoom"))
        .separator()
        .close_window_with_text(ts!("윈도우 닫기", "Close Window"))
        .build()?;
    app.set_menu(
        MenuBuilder::new(app)
            .items(&[&kura, &edit, &view, &window])
            .build()?,
    )?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn install<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    set_menu(app)?;
    delegate::install();
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn refresh<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = set_menu(app) {
        eprintln!("[menu] 앱 메뉴 갱신 실패: {e}");
    }
}

#[cfg(target_os = "macos")]
mod delegate {
    use super::{decide_terminate, FINANCE_GATE};
    use std::ffi::{c_char, c_void};

    type Obj = *mut c_void;
    type Sel = *const c_void;
    type Terminate = extern "C" fn(Obj, Sel, Obj) -> usize;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Obj;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend(receiver: Obj, selector: Sel) -> Obj;
        fn object_getClass(object: Obj) -> Obj;
        fn class_addMethod(class: Obj, selector: Sel, imp: Terminate, types: *const c_char)
            -> bool;
    }

    extern "C" fn should_terminate_imp(_: Obj, _: Sel, _: Obj) -> usize {
        usize::from(decide_terminate(&FINANCE_GATE))
    }

    pub(super) fn install() {
        // Dock 종료는 메뉴 이벤트를 거치지 않아 기존 델리게이트에 종료 판정을 추가한다.
        // 앱 초기화는 메인 스레드에서 실행하며 두 메시지는 인자 없이 객체를 반환한다.
        let installed = unsafe {
            let class = objc_getClass(c"NSApplication".as_ptr());
            let app = objc_msgSend(class, sel_registerName(c"sharedApplication".as_ptr()));
            let delegate = objc_msgSend(app, sel_registerName(c"delegate".as_ptr()));
            !delegate.is_null()
                && class_addMethod(
                    object_getClass(delegate),
                    sel_registerName(c"applicationShouldTerminate:".as_ptr()),
                    should_terminate_imp,
                    c"Q@:@".as_ptr(),
                )
        };
        if !installed {
            eprintln!("[menu] macOS 종료 판정 델리게이트를 등록하지 못했습니다.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::{FinanceOp::*, GateError, GatePhase};

    #[test]
    fn ready_seals_exit_and_repeated_quit_is_allowed() {
        let gate = FinanceGate::new();
        assert!(decide_terminate(&gate));
        assert_eq!(gate.phase(), Ok(GatePhase::Exiting));
        assert_eq!(gate.try_enter(ManualSend).err(), Some(GateError::Exiting));
        assert!(decide_terminate(&gate));
    }

    #[test]
    fn running_operations_block_quit_without_invalidating_the_permit() {
        for op in [
            ManualSend,
            ManualApproval,
            AutoApproval,
            WalletMutation,
            Install,
            Vault,
        ] {
            let gate = FinanceGate::new();
            let permit = gate.try_enter(op).unwrap();
            assert!(!decide_terminate(&gate));
            assert!(gate.validate_before_commit(&permit, false).is_ok());
            drop(permit);
            assert!(decide_terminate(&gate));
        }
    }

    #[test]
    fn updater_restart_keeps_its_phase() {
        let gate = FinanceGate::new();
        let permit = gate.try_enter(Install).unwrap();
        assert!(!decide_terminate(&gate));
        gate.commit_restart(permit).unwrap();
        assert!(decide_terminate(&gate));
        assert_eq!(gate.phase(), Ok(GatePhase::Restarting));
    }

    #[test]
    fn try_begin_user_quit_blocks_busy_and_restarting() {
        let gate = FinanceGate::new();
        let permit = gate.try_enter(ManualSend).unwrap();
        let err = try_begin_user_quit(&gate).expect_err("진행 중 작업이 있으면 종료를 막아야 한다");
        assert!(!err.trim().is_empty());
        drop(permit);

        let install = gate.try_enter(Install).unwrap();
        gate.commit_restart(install).unwrap();
        let err = try_begin_user_quit(&gate).expect_err("업데이트 재시작 중에는 수동 종료를 막아야 한다");
        assert!(!err.trim().is_empty());

        let clean = FinanceGate::new();
        assert!(try_begin_user_quit(&clean).is_ok());
    }
}
