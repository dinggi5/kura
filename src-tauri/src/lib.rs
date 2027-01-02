// Kura 코어 — 로컬 전용 AI 에이전트 지갑의 앱 셸(창 제어 커맨드 및 Tauri 런타임 초기화).

mod address_book;
mod agent_spend;
mod agents;
mod app_lock;
mod app_menu;
mod appwin;
mod autostart;
#[cfg(any(windows, test))]
mod autostart_win;
mod catalog;
mod chain;
mod checkpoint_key;
mod confirm;
mod connect;
mod deposits;
mod fiat;
mod finance;
mod history;
mod i18n;
mod integrity;
mod ipc;
mod limits;
mod lock;
mod notify;
mod project;
#[cfg(windows)]
mod relaunch;
pub(crate) mod rpc_pool;
/// 로컬 데이터 폴더 파일 해석 규칙 정본(공유 크레이트 `kura-shared`).
pub(crate) use kura_shared as policy;
pub(crate) mod seal;
mod secure_store;
mod session;
mod settings;
pub(crate) mod similar;
pub(crate) mod simulate;
mod store;
mod tokens;
mod transfer;
mod tray;
mod trusted;
mod update;
mod vault;
mod wallet;
mod worker;
mod x402;

use finance::FINANCE_GATE;

/// 자리비움 잠금이 blur 후 대기하는 시간(ms, 같은 앱 내 창 전환을 오판하지 않기 위함).
const BLUR_LOCK_DELAY_MS: u64 = 300;

/// 사람 승인이 필요한 동안 팝오버를 최상단에 고정해 표시한다.
/// macOS 14+에서는 백그라운드 앱의 포커스 전환이 제한되므로 always-on-top으로 고정하고 승인 종료 시 해제한다.
#[tauri::command]
fn raise_main_window(app: tauri::AppHandle) {
    // 이미 처리된 요청이면 최상단 고정이 남지 않도록 무시한다.
    let Some(req) = ipc::visible_request() else {
        return;
    };
    // 폴링 캐시와 일치하도록 set_pinned를 통해 설정한다.
    tray::set_pinned(&app, true);
    // 사용자가 이미 닫아 둔 요청이면 다시 표시하지 않는다.
    if tray::user_dismissed(&app, &req.id) {
        return;
    }
    tray::show(&app);
}

/// ⌘W 단축키로 창을 닫는다.
/// 팝오버는 `decorations: false`로 AppKit 기본 닫기가 비활성화되므로 별도 커맨드로 `hide_by_user`를 호출한다.
/// 별도 앱 창에서 호출된 경우 진행 중인 작업이 없을 때만 해당 창을 닫는다.
#[tauri::command]
fn hide_main_window(app: tauri::AppHandle, window: tauri::WebviewWindow) {
    if window.label() == appwin::LABEL {
        if !appwin::close_blocked() {
            let _ = window.close();
        }
        return;
    }
    tray::hide_by_user(&app);
}

/// 승인 처리가 끝나면 최상단 고정 상태를 대기 요청 유무에 맞춰 즉시 갱신한다.
#[tauri::command]
fn release_main_window(app: tauri::AppHandle) {
    tray::sync_always_on_top(&app);
}

/// Dock · 앱 아이콘으로 다시 열면 큰 창을 앞으로 가져온다(승인 대기 중이면 승인 팝오버 표시).
#[cfg(any(target_os = "macos", windows))]
fn reopen(app: &tauri::AppHandle) {
    if ipc::visible_request().is_some() {
        tray::show(app);
    } else {
        appwin::open(app);
    }
}

/// 프로세스가 끝나기 직전 정리. Windows 업데이트는 종료 이벤트 없이 프로세스를 끝내므로 `update`도 직접 부른다.
fn release_runtime() {
    #[cfg(windows)]
    relaunch::stop_listening();
    session::clear();
    worker::shutdown_blocking();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    use app_lock::AppLockOutcome;
    let background_launch = std::env::args().skip(1).any(|a| a == appwin::BACKGROUND_ARG);
    #[cfg(windows)]
    let report = relaunch::acquire_or_hand_off(background_launch);
    #[cfg(not(windows))]
    let report = app_lock::acquire_app_lock_report();
    match report.outcome {
        AppLockOutcome::Held if report.attempts > 1 => {
            eprintln!(
                "[kura] 지갑 폴더 잠금 획득 ({}회, {:?})",
                report.attempts, report.elapsed
            );
        }
        AppLockOutcome::Held => {}
        AppLockOutcome::Busy => {
            eprintln!("[kura] 같은 지갑 폴더를 사용하는 Kura가 이미 실행 중입니다.");
            return;
        }
        AppLockOutcome::Unavailable => {
            eprintln!("[kura] 지갑 폴더를 잠글 수 없어 실행을 중단합니다.");
            return;
        }
    }
    FINANCE_GATE.set_emergency_locked(lock::is_locked());
    let builder = tauri::Builder::default()
        .enable_macos_default_menu(false)
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "app_quit" {
                app_menu::handle_quit(app);
            }
        })
        .plugin(tauri_plugin_opener::init());
    #[cfg(not(windows))]
    let builder = builder.plugin(tauri_plugin_autostart::init(
        tauri_plugin_autostart::MacosLauncher::LaunchAgent,
        Some(vec![appwin::BACKGROUND_ARG]),
    ));
    builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(tray::PopoverState::default())
        .manage(update::PendingUpdate::default())
        .setup(move |app| {
            use tauri::Emitter;
            let handle = app.handle().clone();
            seal::gate::on_change(move |change| {
                seal::gate::apply_change(change);
                let _ = handle.emit("seal-changed", ());
            })
            .map_err(std::io::Error::other)?;
            if settings::wallet_exists() {
                seal::commands::seal_check();
            }
            // 트레이 메뉴 문자열 초기화 전에 언어를 결정한다.
            i18n::init();
            #[cfg(target_os = "macos")]
            app_menu::install(app.handle())?;
            tray::build(app.handle())?;
            // 패키지 관리자 업데이트로 삭제된 자동 시작 설정을 복구한다.
            autostart::reconcile(app.handle());
            // 기존 Claude Code 등록 경로가 어긋났으면 현재 번들로 복구한다(신규 등록은 생성하지 않음).
            connect::spawn_heal();
            // 하트비트 갱신 및 결제 요청 감지 워치독(트레이 생성 후 창 위치 계산이 가능).
            ipc::spawn_watchdog(app.handle());
            // 활성 체인·계정의 온체인 입금 스캔을 시작한다.
            deposits::spawn(app.handle().clone());
            // 미확정 거래 내역의 온체인 결말 확인 작업을 시작한다.
            confirm::spawn(app.handle().clone());
            // 자동화 규칙이 있으면 격리 워커 데몬을 감독한다.
            worker::spawn_supervisor(app.handle().clone());
            // 앱 아이콘 실행 시 기본 큰 창을 바로 열고, 로그인 자동 시작(--background)은 지갑 설정 완료 시 백그라운드 상주한다.
            if appwin::should_open_on_start(background_launch, wallet::needs_setup()) {
                appwin::open(app.handle());
            }
            #[cfg(windows)]
            relaunch::listen(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // 팝오버 닫기는 종료 대신 숨기기로 처리해 백그라운드에서 결제 요청을 계속 수신한다.
            tauri::WindowEvent::CloseRequested { api, .. } => {
                use tauri::Manager;
                // 별도 앱 창은 실제 닫기를 허용하되 금융 작업이나 설치 중에는 보류한다.
                if window.label() == appwin::LABEL {
                    if appwin::close_blocked() {
                        api.prevent_close();
                    }
                    return;
                }
                api.prevent_close();
                // 승인 대기 중 숨김은 사용자 닫힘으로 기록해 만료 직전까지 재표시를 보류한다.
                tray::hide_by_user(window.app_handle());
            }
            tauri::WindowEvent::Focused(false) => {
                use tauri::Manager;
                // 자리비움 잠금: UI 스레드 I/O를 피하기 위해 지연 스레드에서 포커스 이탈 확정 뒤 설정을 확인한다.
                let app = window.app_handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(BLUR_LOCK_DELAY_MS));
                    if !appwin::any_focused(&app)
                        && seal::gate::checked_settings().map_or(true, |s| s.lock_on_blur)
                    {
                        session::clear();
                    }
                });
                // 팝오버만 blur 시 자동 숨김을 적용한다(승인 대기 중에는 tray 측에서 유지).
                if window.label() == "main" {
                    tray::on_blur(window);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            seal::commands::seal_check,
            seal::commands::seal_initialize,
            seal::commands::seal_restore,
            seal::commands::seal_accept,
            seal::commands::seal_reset,
            similar::check_similar_address,
            ipc::risk::payment_risks,
            simulate::preview::preview_payment,
            simulate::preview::preview_send,
            wallet::get_wallet_status,
            wallet::create_wallet,
            wallet::migrate_wallet,
            wallet::verify_wallet_accounts,
            wallet::import_wallet,
            wallet::reveal_mnemonic,
            wallet::mark_backed_up,
            wallet::add_account,
            wallet::switch_account,
            wallet::rename_account,
            transfer::get_balances,
            transfer::send_eth,
            transfer::send_usdc,
            transfer::send_erc20,
            vault::get_vault_status,
            vault::connect_vault,
            vault::disconnect_vault,
            vault::predict_vault_address,
            vault::preview_vault_action,
            vault::execute_vault_action,
            vault::build_vault_owner_calldata,
            tokens::add_token,
            tokens::remove_token,
            settings::get_settings,
            settings::settings_file_broken,
            settings::set_settings,
            settings::save_settings_edit,
            limits::get_today_spend,
            lock::is_locked,
            lock::set_locked,
            history::get_history,
            history::recent_same_payment_secs,
            history::export::export_history,
            history::export::get_export_projects,
            history::verify::get_verify_link,
            ipc::get_pending_request,
            ipc::approve_payment,
            ipc::reject_payment,
            ipc::get_agent_status,
            session::unlock_session,
            session::lock_session,
            session::session_status,
            session::auto_approve_payment,
            history::apply_x402_settlements,
            trusted::is_trusted_addr,
            trusted::get_trusted_addrs,
            trusted::remove_trusted_addr,
            trusted::is_trusted_seller,
            trusted::remove_trusted_seller,
            address_book::get_address_book,
            address_book::set_address_name,
            raise_main_window,
            release_main_window,
            hide_main_window,
            app_menu::quit_app,
            appwin::open_app_window,
            appwin::show_approval,
            autostart::get_autostart,
            autostart::set_autostart,
            settings::set_auto_check_update,
            settings::set_lang,
            settings::get_lang,
            store::get_data_dir_label,
            settings::set_fiat,
            fiat::fiat_rate,
            update::check_update,
            update::install_update,
            connect::get_connect_status,
            connect::get_connect_ready,
            connect::connect_antigravity,
            connect::connect_claude_code,
            connect::connect_codex,
            agents::view::get_agents,
            agents::keys::prepare_agent_key,
            agents::keys::revoke_agent_key,
            agents::view::set_mandate,
            agents::view::end_mandate,
            ipc::agent_view::get_request_agent,
            ipc::agent_view::get_agent_usage,
            agent_spend::repair::agent_spend_health,
            agent_spend::repair::repair_agent_spend,
            agent_spend::repair::release_unresolved,
            project::project_status,
            project::end_project,
            history::savings::get_savings,
            catalog::get_service_catalog,
            catalog::add_custom_service,
            catalog::remove_custom_service,
            worker::commands::get_worker_rules,
            worker::commands::save_worker_rule,
            worker::commands::delete_worker_rule,
            worker::commands::set_worker_paused,
            worker::commands::reset_worker_rules,
            worker::commands::ensure_worker_key,
            worker::commands::revoke_worker_key,
            worker::commands::set_worker_mandate,
            worker::commands::end_worker_mandate,
            worker::commands::run_worker_once,
            worker::commands::get_worker_runs,
            worker::commands::get_worker_status,
            worker::commands::restart_worker,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { ref api, .. } = event {
                if app_menu::decide_terminate(&FINANCE_GATE) {
                    // 워커를 정리하는 동안 새로 켠 Kura가 꺼지는 쪽에 창을 맡기고 물러나지 않게 먼저 닫는다.
                    #[cfg(windows)]
                    relaunch::stop_listening();
                    worker::shutdown_blocking();
                } else {
                    api.prevent_exit();
                }
            }
            if let tauri::RunEvent::Exit = event {
                release_runtime();
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                reopen(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = app;
        });
}

#[cfg(test)]
#[path = "csp_tests.rs"]
mod tests;

#[cfg(test)]
mod update_config_tests;
