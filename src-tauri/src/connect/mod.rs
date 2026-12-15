// AI 연결 — Claude 데스크톱 확장(kura.mcpb) 실행 및 Claude Code 사용자 범위 MCP 등록 커맨드.
// 모든 감지 로직은 `detect`에서 로컬 파일 시스템만 읽으며, 실제 실행 상태 표시는 `ipc::get_agent_status`가 담당한다.

mod detect;
mod register;
#[cfg(test)]
mod tests;

pub(crate) use register::spawn_heal;

use crate::i18n::{tf, ts};
use detect::{
    bundle_short_version, classify_installed_mismatch, desktop_ext_disabled, desktop_ext_installed,
    desktop_installed, find_claude_cli, registerable_mcp_path, registered_cli_command,
};
use register::{reregister, AddWith};
use serde::Serialize;
use std::process::Command;

/// Claude 데스크톱 번들 ID(`open -b`로 지정해 .mcpb 기본 핸들러 변경 환경에서도 Claude로 연다).
const CLAUDE_DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

/// AI 연결 화면 상태(로컬 파일 감지 결과).
#[derive(Serialize)]
pub(crate) struct ConnectStatus {
    /// Claude 데스크톱 앱 설치 여부.
    pub(crate) desktop_installed: bool,
    /// Claude 데스크톱 내 Kura 확장 설치 여부.
    pub(crate) desktop_ext_installed: bool,
    /// 확장이 설치돼 있으나 설정에서 명시적으로 비활성화된 상태.
    pub(crate) desktop_ext_disabled: bool,
    /// 감지된 claude CLI 절대 경로.
    pub(crate) cli_path: Option<String>,
    /// 사용자 범위 mcpServers의 kura 항목이 현재 빌드의 kura-mcp 경로와 일치하는지 여부.
    pub(crate) cli_registered: bool,
    /// kura 항목은 존재하나 command가 다른 경로를 가리키는 경우.
    pub(crate) cli_registered_other: bool,
    /// 등록·안내에 사용할 kura-mcp 절대 경로(임시 위치 실행 시 설치본 경로로 해석).
    pub(crate) mcp_path: Option<String>,
    /// App Translocation 또는 읽기 전용 DMG 볼륨 등 임시 위치에서 실행 중인지 여부.
    pub(crate) temp_location: bool,
    /// 현재 실행 중인 앱 버전.
    pub(crate) app_version: String,
    /// 임시 위치 실행 중 해석된 설치본 버전이 현재 실행 앱과 다를 때 해당 버전 문자열.
    pub(crate) installed_version_mismatch: Option<String>,
}

/// Claude Code 등록 대행 실패 정보.
/// 수동 재등록 명령(`remove` 후 `add`) 실패 시 기존 등록이 유실될 수 있으므로 복원 명령을 함께 제공한다.
#[derive(Serialize)]
pub(crate) struct ConnectError {
    pub(crate) message: String,
    /// 기존 kura 항목을 복원하는 `claude mcp add-json` 명령(이전 항목이 있었을 때만 Some).
    pub(crate) restore_command: Option<String>,
}

/// AI 연결 화면에 표시할 로컬 감지 상태를 반환한다.
#[tauri::command]
pub(crate) fn get_connect_status() -> ConnectStatus {
    let (mcp, temp_location) = registerable_mcp_path();
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let installed_version_mismatch = classify_installed_mismatch(
        temp_location,
        mcp.as_deref(),
        &app_version,
        bundle_short_version,
    );
    let mcp_path = mcp.map(|p| p.to_string_lossy().into_owned());
    let registered_cmd = registered_cli_command();
    let matches = match (&registered_cmd, &mcp_path) {
        (Some(cmd), Some(ours)) => cmd == ours,
        _ => false,
    };
    ConnectStatus {
        desktop_installed: desktop_installed(),
        desktop_ext_installed: desktop_ext_installed(),
        desktop_ext_disabled: desktop_ext_disabled(),
        cli_path: find_claude_cli().map(|p| p.to_string_lossy().into_owned()),
        cli_registered: matches,
        cli_registered_other: registered_cmd.is_some() && !matches,
        mcp_path,
        temp_location,
        app_version,
        installed_version_mismatch,
    }
}

/// 동봉된 `kura.mcpb` 확장을 Claude 데스크톱으로 열어 설치 다이얼로그를 표시한다.
#[tauri::command]
pub(crate) fn connect_claude_desktop(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::path::BaseDirectory;
    use tauri::Manager;
    if !desktop_installed() {
        return Err(ts!(
            "Claude 데스크톱이 설치돼 있지 않아요. claude.ai/download 에서 먼저 설치하세요.",
            "The Claude desktop app isn't installed. Get it from claude.ai/download first."
        )
        .into());
    }
    let mcpb = app
        .path()
        .resolve("kura.mcpb", BaseDirectory::Resource)
        .map_err(|e| {
            tf!(
                "동봉된 확장을 찾지 못했어요: {e}",
                "Couldn't find the bundled extension: {e}"
            )
        })?;
    if !mcpb.is_file() {
        return Err(ts!(
            "동봉된 확장(kura.mcpb)이 이 빌드에 없어요. 앱을 다시 설치해 보세요.",
            "This build has no bundled extension (kura.mcpb). Try reinstalling the app."
        )
        .into());
    }
    // PATH 오염을 피하기 위해 /usr/bin/open 절대 경로를 사용한다.
    let out = Command::new("/usr/bin/open")
        .args(["-b", CLAUDE_DESKTOP_BUNDLE_ID])
        .arg(&mcpb)
        .output()
        .map_err(|e| {
            tf!(
                "Claude 데스크톱을 열지 못했어요: {e}",
                "Couldn't open the Claude desktop app: {e}"
            )
        })?;
    if !out.status.success() {
        return Err(tf!(
            "Claude 데스크톱을 열지 못했어요: {}",
            "Couldn't open the Claude desktop app: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// claude CLI에 사용자 범위(`--scope user`)로 `kura` MCP 서버를 등록한다.
/// GUI 앱의 작업 디렉터리에 종속되지 않도록 기본(local) 대신 user 범위를 사용한다.
#[tauri::command]
pub(crate) fn connect_claude_code() -> Result<(), ConnectError> {
    let bare = |message: String| ConnectError {
        message,
        restore_command: None,
    };
    let Some(cli) = find_claude_cli() else {
        return Err(bare(
            ts!(
                "claude 명령을 찾지 못했어요. 아래 수동 등록 명령을 터미널에서 실행하세요.",
                "Couldn't find the claude command. Run the manual command below in a terminal."
            )
            .into(),
        ));
    };
    let (mcp, temp) = registerable_mcp_path();
    let Some(mcp) = mcp else {
        if temp {
            // 마운트 해제·재실행 시 무효화되는 임시 경로 등록을 차단한다.
            return Err(bare(
                ts!(
                    "앱이 임시 위치(디스크 이미지 등)에서 실행 중이라 등록할 경로가 없어요. \
                     Kura 를 응용 프로그램 폴더로 옮겨서 실행한 뒤 다시 연결하세요.",
                    "The app is running from a temporary location (a disk image, for example), so \
                     there's no path worth registering. Move Kura to your Applications folder, \
                     open it from there, and connect again."
                )
                .into(),
            ));
        }
        return Err(bare(
            ts!(
                "이 빌드에 kura-mcp 가 없어요. 앱을 다시 설치해 보세요.",
                "This build has no kura-mcp. Try reinstalling the app."
            )
            .into(),
        ));
    };
    reregister(&cli, AddWith::Path(&mcp))
}

/// Claude 실행 시 현재 앱으로 연결되는 등록이 하나 이상 준비됐는지 반환한다(폴링용 경량 파일 검사).
#[tauri::command]
pub(crate) fn get_connect_ready() -> bool {
    let cli = match (registered_cli_command(), registerable_mcp_path().0) {
        (Some(cmd), Some(ours)) => std::path::Path::new(&cmd) == ours,
        _ => false,
    };
    cli || (desktop_ext_installed() && !desktop_ext_disabled())
}
