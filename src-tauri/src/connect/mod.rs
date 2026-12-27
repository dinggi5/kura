// AI 연결 — Antigravity · Claude Code · Codex 사용자 범위 MCP 등록 대행과 자가 복구.
// 감지는 모두 이 맥의 로컬 파일만 읽으며, 실제 실행 상태 표시는 `ipc::get_agent_status`가 담당한다.

mod antigravity;
mod claude_code;
mod codex;
mod common;
mod cursor;
mod desktop;
mod fsutil;
mod json_mcp;
mod process;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_clients;

use common::{
    bundle_short_version, classify_installed_mismatch, entry_has_agent, heal_target,
    registerable_mcp_path,
};
use desktop::{desktop_ext_status, desktop_installed};
use serde::Serialize;
use std::path::Path;

/// AI 연결 화면 상태(로컬 파일 감지 결과).
#[derive(Serialize)]
pub(crate) struct ConnectStatus {
    /// Claude 데스크톱 앱 설치 여부.
    pub(crate) desktop_installed: bool,
    /// Claude 데스크톱 내 Kura 확장 설치 여부.
    pub(crate) desktop_ext_installed: bool,
    /// 확장이 설치돼 있으나 설정에서 명시적으로 비활성화된 상태.
    pub(crate) desktop_ext_disabled: bool,
    /// 설치된 확장 manifest env에 `KURA_AGENT=claude-desktop`이 들어 있는지.
    pub(crate) desktop_ext_keyed: bool,
    /// Antigravity 설정 폴더(`~/.gemini/config`)가 있다.
    pub(crate) ag_installed: bool,
    /// Antigravity 설정 파일 경로(수동 안내용).
    pub(crate) ag_config_path: Option<String>,
    /// Antigravity kura 항목이 현재 빌드의 kura-mcp를 가리킨다.
    pub(crate) ag_registered: bool,
    /// kura 항목은 있으나 다른 경로를 가리킨다.
    pub(crate) ag_registered_other: bool,
    /// 그 항목 env에 `KURA_AGENT=antigravity`가 있다.
    pub(crate) ag_keyed: bool,
    /// 감지된 claude CLI 절대 경로.
    pub(crate) cli_path: Option<String>,
    /// 사용자 범위 mcpServers의 kura 항목이 현재 빌드의 kura-mcp 경로와 일치하는지 여부.
    pub(crate) cli_registered: bool,
    /// kura 항목은 존재하나 command가 다른 경로를 가리키는 경우.
    pub(crate) cli_registered_other: bool,
    /// 그 항목 env에 `KURA_AGENT=claude-code`가 있다.
    pub(crate) cli_keyed: bool,
    /// 감지된 codex CLI 절대 경로.
    pub(crate) codex_path: Option<String>,
    /// Codex `[mcp_servers.kura]` command가 현재 빌드의 kura-mcp와 같다.
    pub(crate) codex_registered: bool,
    pub(crate) codex_registered_other: bool,
    /// 그 항목 env에 `KURA_AGENT=codex`가 있다.
    pub(crate) codex_keyed: bool,
    /// Cursor 설치 여부(`~/.cursor` 또는 Cursor.app 존재).
    pub(crate) cursor_installed: bool,
    /// Cursor 설정 파일 경로(`~/.cursor/mcp.json`).
    pub(crate) cursor_path: Option<String>,
    /// Cursor kura 항목이 현재 빌드의 kura-mcp를 가리킨다.
    pub(crate) cursor_registered: bool,
    /// kura 항목은 있으나 다른 경로를 가리킨다.
    pub(crate) cursor_registered_other: bool,
    /// 그 항목 env에 `KURA_AGENT=cursor`가 있다.
    pub(crate) cursor_registered_keyed: bool,
    /// 등록·안내에 사용할 kura-mcp 절대 경로(임시 위치 실행 시 설치본 경로로 해석).
    pub(crate) mcp_path: Option<String>,
    /// App Translocation 또는 읽기 전용 DMG 볼륨 등 임시 위치에서 실행 중인지 여부.
    pub(crate) temp_location: bool,
    /// 현재 실행 중인 앱 버전.
    pub(crate) app_version: String,
    /// 임시 위치 실행 중 해석된 설치본 버전이 현재 실행 앱과 다를 때 해당 버전 문자열.
    pub(crate) installed_version_mismatch: Option<String>,
}

/// 등록 대행 실패 정보.
/// 수동 재등록(`remove` 후 `add`)이 또 실패하면 기존 등록이 유실될 수 있어 복원 명령을 함께 준다.
#[derive(Serialize, Debug)]
pub(crate) struct ConnectError {
    /// 사람이 읽는 실패 사유(잠금이면 `SEAL_NEEDS_UNLOCK` 포함).
    pub(crate) message: String,
    /// 기존 kura 항목을 되살리는 명령(이전 항목이 있었을 때만 Some, 비밀 값은 가림).
    pub(crate) restore_command: Option<String>,
}

/// 자동 파일 등록·자가 복구를 대행하는 AI 하나. 새 AI는 이 트레이트를 구현한 파일 하나와 `CLIENTS` 한 줄로 붙인다.
pub(crate) trait AiClient: Sync {
    /// 에이전트 id(`kura_shared::agent::AGENT_IDS`의 하나).
    fn id(&self) -> &'static str;
    /// 에이전트 키를 준비하고 사용자 범위 MCP 등록을 대행한다(프로세스·파일을 기다리는 블로킹 호출).
    fn register_blocking(&self, password: Option<String>) -> Result<(), ConnectError>;
    /// 기존 kura 항목의 command가 죽었거나 다른 번들이면 `ours`로 고친다(항목이 없으면 아무것도 안 한다).
    fn heal_blocking(&self, ours: &Path) -> Option<String>;
}

/// 자동 파일 등록·자가 복구 대상 기본 3종(Antigravity · Claude Code · Codex).
pub(crate) static CLIENTS: &[&dyn AiClient] = &[
    &antigravity::Antigravity,
    &claude_code::ClaudeCode,
    &codex::Codex,
];

fn client(id: &str) -> Option<&'static dyn AiClient> {
    CLIENTS.iter().copied().find(|c| c.id() == id)
}

/// 프로세스를 기다리는 동안 화면이 얼지 않게 블로킹 스레드에서 등록한다.
async fn register_in_background(
    id: &'static str,
    password: Option<String>,
) -> Result<(), ConnectError> {
    tauri::async_runtime::spawn_blocking(move || match client(id) {
        Some(c) => c.register_blocking(password),
        None => Err(common::bare(format!("unknown AI: {id}"))),
    })
    .await
    .unwrap_or_else(|e| Err(common::bare(e.to_string())))
}

fn same_cmd(cmd: &Option<String>, ours: &Option<String>) -> bool {
    matches!((cmd, ours), (Some(c), Some(o)) if c == o)
}

fn json_cmd(entry: Option<&serde_json::Value>) -> Option<String> {
    entry?
        .get("command")?
        .as_str()
        .map(str::to_string)
}

fn read_connect_status() -> ConnectStatus {
    let (mcp, temp_location) = registerable_mcp_path();
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let installed_version_mismatch = classify_installed_mismatch(
        temp_location,
        mcp.as_deref(),
        &app_version,
        bundle_short_version,
    );
    let mcp_path = mcp.map(|p| p.to_string_lossy().into_owned());

    let desktop_ext = desktop_ext_status();

    let ag = antigravity::read_entry();
    let ag_cmd = json_cmd(ag.entry.as_ref());
    let ag_registered = same_cmd(&ag_cmd, &mcp_path);

    let cli_entry = claude_code::registered_cli_entry();
    let cli_cmd = json_cmd(cli_entry.as_ref());
    let cli_registered = same_cmd(&cli_cmd, &mcp_path);

    let codex_entry = codex::registered_entry();
    let codex_cmd = codex_entry.as_ref().and_then(|e| e.command.clone());
    let codex_registered = same_cmd(&codex_cmd, &mcp_path);

    let cursor_entry = cursor::read_entry();
    let cursor_cmd = json_cmd(cursor_entry.as_ref());
    let cursor_registered = same_cmd(&cursor_cmd, &mcp_path);

    ConnectStatus {
        desktop_installed: desktop_installed(),
        desktop_ext_installed: desktop_ext.installed,
        desktop_ext_disabled: desktop_ext.disabled,
        desktop_ext_keyed: desktop_ext.keyed,
        ag_installed: ag.installed,
        ag_config_path: antigravity::config_path().map(|p| p.to_string_lossy().into_owned()),
        ag_registered,
        ag_registered_other: ag_cmd.is_some() && !ag_registered,
        ag_keyed: ag
            .entry
            .as_ref()
            .is_some_and(|e| entry_has_agent(e, antigravity::ID)),
        cli_path: claude_code::find_claude_cli().map(|p| p.to_string_lossy().into_owned()),
        cli_registered,
        cli_registered_other: cli_cmd.is_some() && !cli_registered,
        cli_keyed: cli_entry
            .as_ref()
            .is_some_and(|e| entry_has_agent(e, claude_code::ID)),
        codex_path: codex::find_codex_cli().map(|p| p.to_string_lossy().into_owned()),
        codex_registered,
        codex_registered_other: codex_cmd.is_some() && !codex_registered,
        codex_keyed: codex_entry.as_ref().is_some_and(|e| e.keyed),
        cursor_installed: cursor::cursor_installed(),
        cursor_path: cursor::config_path().map(|p| p.to_string_lossy().into_owned()),
        cursor_registered,
        cursor_registered_other: cursor_cmd.is_some() && !cursor_registered,
        cursor_registered_keyed: cursor_entry
            .as_ref()
            .is_some_and(|e| entry_has_agent(e, cursor::ID)),
        mcp_path,
        temp_location,
        app_version,
        installed_version_mismatch,
    }
}

/// AI 연결 화면에 표시할 로컬 감지 상태를 블로킹 스레드에서 읽어 메인 스레드 지연을 막는다.
#[tauri::command]
pub(crate) async fn get_connect_status() -> Result<ConnectStatus, String> {
    tauri::async_runtime::spawn_blocking(read_connect_status)
        .await
        .map_err(|e| e.to_string())
}

/// Antigravity 설정 파일에 kura를 등록한다(실행 중인 Antigravity는 다시 시작해야 읽는다).
#[tauri::command]
pub(crate) async fn connect_antigravity(password: Option<String>) -> Result<(), ConnectError> {
    register_in_background(antigravity::ID, password).await
}

/// claude CLI에 사용자 범위(`--scope user`)로 kura를 등록한다.
/// GUI 앱의 작업 디렉터리에 종속되지 않도록 기본(local) 대신 user 범위를 사용한다.
#[tauri::command]
pub(crate) async fn connect_claude_code(password: Option<String>) -> Result<(), ConnectError> {
    register_in_background(claude_code::ID, password).await
}

/// codex CLI에 kura를 등록한다.
#[tauri::command]
pub(crate) async fn connect_codex(password: Option<String>) -> Result<(), ConnectError> {
    register_in_background(codex::ID, password).await
}

/// Cursor 설정 파일(`~/.cursor/mcp.json`)에 kura를 등록한다(호환 커맨드, 시작 시 자가 복구 대상 아님).
#[tauri::command]
pub(crate) async fn connect_cursor(password: Option<String>) -> Result<(), ConnectError> {
    tauri::async_runtime::spawn_blocking(move || cursor::register(password))
        .await
        .unwrap_or_else(|e| Err(common::bare(e.to_string())))
}

/// `claude-desktop` 키를 준비하고 동봉된 `kura.mcpb` 확장을 Claude 데스크톱으로 열어 설치 창을 표시한다.
#[tauri::command]
pub(crate) async fn connect_claude_desktop(
    app: tauri::AppHandle,
    password: Option<String>,
) -> Result<(), ConnectError> {
    tauri::async_runtime::spawn_blocking(move || desktop::connect_blocking(&app, password))
        .await
        .unwrap_or_else(|e| Err(common::bare(e.to_string())))
}

/// 현재 앱으로 연결되는 기본 AI(Antigravity · Claude Code · Codex) 등록이 하나 이상 준비됐는지 반환한다(폴링용 경량 파일 검사).
#[tauri::command]
pub(crate) fn get_connect_ready() -> bool {
    let ours = registerable_mcp_path()
        .0
        .map(|p| p.to_string_lossy().into_owned());
    let ag = json_cmd(antigravity::read_entry().entry.as_ref());
    let cli = claude_code::registered_cli_command();
    let codex = codex::registered_entry().and_then(|e| e.command);
    [ag, cli, codex].iter().any(|c| same_cmd(c, &ours))
}

fn heal_clients(ours: &Path) -> Vec<String> {
    CLIENTS
        .iter()
        .filter_map(|c| c.heal_blocking(ours))
        .collect()
}

/// 시작 시 백그라운드에서 Codex 설정 폴더를 확정하고, 기본 3종 AI의 기존 kura 등록 경로가 어긋났으면 현재 번들로 고친다.
/// 정식 앱 번들에서만 고치며, 항목이 없으면 동의 없이 새로 만들지 않고 키도 발급하지 않는다.
pub(crate) fn spawn_heal() {
    std::thread::spawn(|| {
        codex::probe_codex_home();
        let Some(ours) = heal_target() else { return };
        for msg in heal_clients(&ours) {
            eprintln!("[kura] {msg}");
        }
    });
}
