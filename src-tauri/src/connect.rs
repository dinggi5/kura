// AI 연결 — Claude 데스크톱 확장(kura.mcpb) 실행 및 Claude Code 사용자 범위 MCP 등록 관리.
// 모든 감지 로직은 로컬 파일 시스템만 읽으며, 실제 실행 상태 표시는 `ipc::get_agent_status`가 담당한다.

use crate::i18n::{tf, ts};
use serde::Serialize;
use std::path::PathBuf;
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

/// 셸 인자용 작은따옴표 이스케이프(내부 `'`를 `'\''`로 치환).
fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 임시 실행 위치(App Translocation 또는 읽기 전용 /Volumes 마운트)인지 판정한다.
/// 외장 디스크의 정상 설치를 배제하지 않도록 /Volumes는 읽기 전용 볼륨만 임시로 간주한다.
fn classify_temp_location(
    p: &std::path::Path,
    volume_is_read_only: impl Fn(&std::path::Path) -> bool,
) -> bool {
    // /var는 /private/var의 심볼릭 링크이므로 둘 다 검사한다.
    let s = p.to_string_lossy();
    if s.starts_with("/private/var/folders/") || s.starts_with("/var/folders/") {
        return true;
    }
    s.starts_with("/Volumes/") && volume_is_read_only(p)
}

/// 경로가 속한 파일시스템이 읽기 전용 마운트(MNT_RDONLY)인지 확인한다(조회 실패 시 false).
fn volume_is_read_only(p: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(c.as_ptr(), &mut fs) };
    rc == 0 && (fs.f_flags & libc::MNT_RDONLY as u32) != 0
}

fn path_is_temp_location(p: &std::path::Path) -> bool {
    classify_temp_location(p, volume_is_read_only)
}

/// 설치된 Kura.app 내 kura-mcp 경로를 `/Applications` → `~/Applications` 순으로 찾는다.
fn installed_mcp_path() -> Option<PathBuf> {
    let mut apps = vec![PathBuf::from("/Applications/Kura.app")];
    if let Some(h) = dirs::home_dir() {
        apps.push(h.join("Applications/Kura.app"));
    }
    apps.into_iter()
        .map(|a| a.join("Contents/MacOS/kura-mcp"))
        .find(|p| p.is_file())
}

/// 등록 가능한 kura-mcp 절대 경로와 임시 위치 실행 여부를 반환한다.
/// 임시 위치에서 실행 중이면 사라질 경로 대신 설치본 경로로 해석한다.
fn registerable_mcp_path() -> (Option<PathBuf>, bool) {
    let Ok(exe) = std::env::current_exe() else {
        return (None, false);
    };
    if path_is_temp_location(&exe) {
        return (installed_mcp_path(), true);
    }
    let p = exe.parent().map(|d| d.join("kura-mcp"));
    (p.filter(|p| p.is_file()), false)
}

/// `/usr/bin/plutil`로 앱 번들의 `CFBundleShortVersionString`을 읽는다(PATH 오염 방지 및 바이너리 plist 지원).
fn bundle_short_version(app: &std::path::Path) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// 임시 위치 실행 중 해석된 설치본의 버전이 현재 실행 버전과 다르면 설치본 버전을 반환한다.
fn classify_installed_mismatch(
    temp_location: bool,
    mcp_path: Option<&std::path::Path>,
    running_version: &str,
    read_version: impl Fn(&std::path::Path) -> Option<String>,
) -> Option<String> {
    if !temp_location {
        return None;
    }
    let app = mcp_path?.parent()?.parent()?.parent()?;
    let installed = read_version(app)?;
    (installed != running_version).then_some(installed)
}

/// Claude 데스크톱 설치 여부를 확인한다(표준 폴더 우선, 미발견 시 `/usr/bin/mdfind`로 번들 ID 검색).
fn desktop_installed() -> bool {
    if PathBuf::from("/Applications/Claude.app").is_dir()
        || dirs::home_dir().is_some_and(|h| h.join("Applications/Claude.app").is_dir())
    {
        return true;
    }
    Command::new("/usr/bin/mdfind")
        .arg(format!(
            "kMDItemCFBundleIdentifier == '{CLAUDE_DESKTOP_BUNDLE_ID}'"
        ))
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
}

/// 확장 manifest JSON의 name이 `"kura"`인지 확인한다.
fn manifest_is_kura(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|n| n == "kura"))
        .unwrap_or(false)
}

fn claude_support_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join("Library/Application Support/Claude"))
}

/// Claude 데스크톱 확장 폴더에서 kura 확장 디렉터리를 찾는다.
fn kura_ext_dir() -> Option<PathBuf> {
    let entries = std::fs::read_dir(claude_support_dir()?.join("Claude Extensions")).ok()?;
    entries.flatten().map(|e| e.path()).find(|p| {
        std::fs::read_to_string(p.join("manifest.json"))
            .map(|s| manifest_is_kura(&s))
            .unwrap_or(false)
    })
}

fn desktop_ext_installed() -> bool {
    kura_ext_dir().is_some()
}

/// 확장 설정 JSON에서 `isEnabled`가 명시적으로 `false`인지 확인한다(파싱 실패 시 false).
fn ext_settings_disabled(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("isEnabled").and_then(|b| b.as_bool()))
        == Some(false)
}

/// kura 확장이 설치돼 있으나 설정에서 비활성화돼 있는지 확인한다.
fn desktop_ext_disabled() -> bool {
    let (Some(dir), Some(support)) = (kura_ext_dir(), claude_support_dir()) else {
        return false;
    };
    let Some(id) = dir.file_name() else {
        return false;
    };
    let mut name = id.to_os_string();
    name.push(".json");
    std::fs::read_to_string(support.join("Claude Extensions Settings").join(name))
        .map(|s| ext_settings_disabled(&s))
        .unwrap_or(false)
}

/// claude CLI 절대 경로를 찾는다(GUI 환경의 제한된 PATH를 보완하기 위해 표준 설치 경로를 우선 탐색).
fn find_claude_cli() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local/bin/claude")); // 공식 네이티브 설치
        candidates.push(home.join(".claude/local/claude")); // 구 로컬 설치
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/claude"));
    candidates.push(PathBuf::from("/usr/local/bin/claude"));
    if let Ok(path) = std::env::var("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join("claude")));
    }
    // 공식 설치가 심볼릭 링크이므로 링크를 따라가는 is_file을 사용한다.
    candidates.into_iter().find(|p| p.is_file())
}

/// 사용자 범위 `.claude.json`의 `mcpServers.kura` 항목 전체를 반환한다(실패 시 `add-json` 원복에 사용).
fn claude_json_kura_entry(json: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()?
        .get("mcpServers")?
        .get("kura")
        .cloned()
        .filter(|v| !v.is_null())
}

/// 사용자 범위 `mcpServers.kura`의 `command` 경로를 반환한다(프로젝트 범위는 제외).
fn claude_json_kura_command(json: &str) -> Option<String> {
    claude_json_kura_entry(json)?
        .get("command")?
        .as_str()
        .map(|s| s.to_string())
}

/// `CLAUDE_CONFIG_DIR`을 우선 반영해 claude CLI가 읽는 `.claude.json` 경로를 반환한다.
fn claude_json_path() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir).join(".claude.json"));
        }
    }
    dirs::home_dir().map(|h| h.join(".claude.json"))
}

fn read_claude_json() -> Option<String> {
    std::fs::read_to_string(claude_json_path()?).ok()
}

fn registered_cli_command() -> Option<String> {
    read_claude_json().and_then(|s| claude_json_kura_command(&s))
}

fn registered_cli_entry() -> Option<serde_json::Value> {
    read_claude_json().and_then(|s| claude_json_kura_entry(&s))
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

/// `reregister`가 새 등록을 작성하는 방식.
enum AddWith<'a> {
    /// `claude mcp add --scope user kura -- <경로>`.
    Path(&'a std::path::Path),
    /// `claude mcp add-json --scope user kura <json>`(기존 args·env를 유지한 채 command만 갱신).
    Json(String),
}

/// 기존 `kura` 등록을 제거하고 새로 등록한다(멱등 재등록).
/// 제거 전 기존 항목을 스냅숏해 두고, 새 등록이 실패하면 `add-json`으로 복원을 시도한다.
fn reregister(cli: &std::path::Path, add: AddWith) -> Result<(), ConnectError> {
    let old_entry = registered_cli_entry();
    let _ = Command::new(cli)
        .args(["mcp", "remove", "--scope", "user", "kura"])
        .output();
    let mut cmd = Command::new(cli);
    match &add {
        AddWith::Path(mcp) => cmd
            .args(["mcp", "add", "--scope", "user", "kura", "--"])
            .arg(mcp),
        AddWith::Json(json) => cmd
            .args(["mcp", "add-json", "--scope", "user", "kura"])
            .arg(json),
    };
    let failure = match cmd.output() {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => tf!(
            "등록 실패: {}",
            "Registration failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => tf!("claude 실행 실패: {e}", "Couldn't run claude: {e}"),
    };
    let (restore_note, restore_command) = match old_entry {
        Some(old) => {
            let old_json = old.to_string();
            let restored = Command::new(cli)
                .args(["mcp", "add-json", "--scope", "user", "kura"])
                .arg(&old_json)
                .output()
                .is_ok_and(|o| o.status.success());
            let note = if restored {
                ts!(
                    " 기존 등록은 그대로 되돌려 놨어요.",
                    " Your previous entry was put back."
                )
            } else {
                ts!(" 기존 kura 등록을 복원하지 못했어요 — 아래 명령으로 직접 등록하세요.", " Couldn't restore your previous kura entry — register it yourself with the command below.")
            };
            // 자동 복원 성공 여부와 무관하게 수동 재시도 중 유실 시 되돌릴 수 있도록 복원 명령을 포함한다.
            (
                note,
                Some(format!(
                    "claude mcp add-json --scope user kura {}",
                    shell_single_quote(&old_json)
                )),
            )
        }
        None => ("", None),
    };
    Err(ConnectError {
        message: format!("{failure}{restore_note}"),
        restore_command,
    })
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

/// 실행 파일이 `.app/Contents/MacOS/` 번들 내부인지 확인한다.
fn is_app_bundle_exe(exe: &std::path::Path) -> bool {
    let Some(macos) = exe.parent() else { return false };
    let Some(contents) = macos.parent() else { return false };
    let Some(app) = contents.parent() else { return false };
    macos.file_name().is_some_and(|n| n == "MacOS")
        && contents.file_name().is_some_and(|n| n == "Contents")
        && app.extension().is_some_and(|e| e == "app")
}

/// 기존 Claude Code 등록을 현재 설치본으로 자가 복구할지 판정한다.
/// 파일명이 `kura-mcp`이면서 존재하지 않거나, 임시 위치이거나, 다른 `.app` 번들을 가리킬 때만 복구한다
/// (살아 있는 번들 외 개발 경로·래퍼 스크립트는 건드리지 않는다).
fn should_heal(
    old: &str,
    ours: &std::path::Path,
    exists: impl Fn(&std::path::Path) -> bool,
    is_temp: impl Fn(&std::path::Path) -> bool,
) -> bool {
    let old = std::path::Path::new(old);
    if old == ours || old.file_name().is_none_or(|n| n != "kura-mcp") {
        return false;
    }
    !exists(old) || is_temp(old) || is_app_bundle_exe(old)
}

/// 시작 시 백그라운드에서 기존 Claude Code 등록 경로가 어긋났으면 현재 번들로 복구한다.
/// 정식 앱 번들에서만 실행하며, 기존 `kura` 등록이 없으면 동의 없이 새 등록을 만들지 않는다.
pub(crate) fn spawn_heal() {
    std::thread::spawn(|| {
        if let Some(msg) = heal_cli_registration() {
            eprintln!("[kura] {msg}");
        }
    });
}

fn heal_cli_registration() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    if !is_app_bundle_exe(&exe) || path_is_temp_location(&exe) {
        return None;
    }
    let ours = exe.parent()?.join("kura-mcp");
    if !ours.is_file() {
        return None;
    }
    let entry = registered_cli_entry()?;
    let old = entry.get("command")?.as_str()?.to_string();
    if !should_heal(&old, &ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    let cli = find_claude_cli()?;
    let mut next = entry.clone();
    next["command"] = serde_json::Value::String(ours.to_string_lossy().into_owned());
    Some(match reregister(&cli, AddWith::Json(next.to_string())) {
        Ok(()) => format!("Claude Code 등록을 이 앱으로 고쳤어요: {old} → {}", ours.display()),
        Err(e) => format!("Claude Code 등록 고치기 실패(옛 등록 유지 시도): {}", e.message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // manifest의 name이 정확히 "kura"일 때만 일치한다.
    #[test]
    fn manifest_detection() {
        assert!(manifest_is_kura(r#"{"name":"kura","version":"0.1.2"}"#));
        assert!(!manifest_is_kura(r#"{"name":"kura-fake"}"#));
        assert!(!manifest_is_kura(r#"{"version":"1.0"}"#));
        assert!(!manifest_is_kura("not json"));
    }

    // 사용자 범위 mcpServers의 command만 추출하고 프로젝트 범위는 제외한다.
    #[test]
    fn claude_json_detection() {
        assert_eq!(
            claude_json_kura_command(r#"{"mcpServers":{"kura":{"command":"/a/kura-mcp"}}}"#),
            Some("/a/kura-mcp".to_string())
        );
        assert_eq!(
            claude_json_kura_command(r#"{"mcpServers":{"playwright":{}}}"#),
            None
        );
        assert_eq!(
            claude_json_kura_command(r#"{"mcpServers":{"kura":{}}}"#),
            None
        );
        assert_eq!(
            claude_json_kura_command(
                r#"{"projects":{"/a":{"mcpServers":{"kura":{"command":"x"}}}}}"#
            ),
            None
        );
        assert_eq!(claude_json_kura_command("{}"), None);
        assert_eq!(claude_json_kura_command("broken"), None);
    }

    // 원복용 스냅숏은 command가 없는 항목도 유지하고 null·부재는 None을 반환한다.
    #[test]
    fn claude_json_entry_snapshot() {
        let json = r#"{"mcpServers":{"kura":{"type":"stdio","command":"/a/kura-mcp","args":[]}}}"#;
        let entry = claude_json_kura_entry(json).expect("항목이 있어야 한다");
        assert_eq!(entry["command"], "/a/kura-mcp");
        assert_eq!(entry["type"], "stdio");
        assert!(claude_json_kura_entry(r#"{"mcpServers":{"kura":{}}}"#).is_some());
        assert_eq!(
            claude_json_kura_entry(r#"{"mcpServers":{"kura":null}}"#),
            None
        );
        assert_eq!(claude_json_kura_entry(r#"{"mcpServers":{}}"#), None);
        assert_eq!(claude_json_kura_entry("{}"), None);
    }

    // App Translocation과 읽기 전용 /Volumes 마운트만 임시 위치로 판정한다.
    #[test]
    fn temp_location_detection() {
        use std::path::Path;
        let ro = |_: &Path| true;
        let rw = |_: &Path| false;
        assert!(classify_temp_location(
            Path::new(
                "/private/var/folders/ab/xyz/T/AppTranslocation/UUID/d/Kura.app/Contents/MacOS/kura"
            ),
            rw,
        ));
        assert!(classify_temp_location(
            Path::new("/var/folders/ab/xyz/T/AppTranslocation/UUID/d/Kura.app/Contents/MacOS/kura"),
            rw,
        ));
        assert!(classify_temp_location(
            Path::new("/Volumes/Kura 0.1.2/Kura.app/Contents/MacOS/kura"),
            ro,
        ));
        assert!(!classify_temp_location(
            Path::new("/Volumes/외장SSD/Applications/Kura.app/Contents/MacOS/kura"),
            rw,
        ));
        assert!(!classify_temp_location(
            Path::new("/Applications/Kura.app/Contents/MacOS/kura"),
            ro,
        ));
        assert!(!classify_temp_location(
            Path::new("/Users/a/Applications/Kura.app/Contents/MacOS/kura"),
            rw,
        ));
        assert!(!classify_temp_location(
            Path::new("/Users/a/src/kura/src-tauri/target/debug/kura"),
            rw,
        ));
    }

    // 임시 실행 중 설치본과 실행 버전 불일치 감지를 검증한다.
    #[test]
    fn installed_version_mismatch_detection() {
        use std::path::{Path, PathBuf};
        let mcp: PathBuf = "/Applications/Kura.app/Contents/MacOS/kura-mcp".into();
        let reads = |v: &'static str| move |_: &Path| Some(v.to_string());

        assert_eq!(
            classify_installed_mismatch(false, Some(&mcp), "0.2.1", reads("0.2.0")),
            None
        );
        assert_eq!(
            classify_installed_mismatch(true, Some(&mcp), "0.2.1", reads("0.2.0")),
            Some("0.2.0".to_string())
        );
        assert_eq!(
            classify_installed_mismatch(true, Some(&mcp), "0.2.1", reads("0.2.1")),
            None
        );
        assert_eq!(
            classify_installed_mismatch(true, None, "0.2.1", reads("0.2.0")),
            None
        );
        assert_eq!(
            classify_installed_mismatch(true, Some(&mcp), "0.2.1", |_: &Path| None),
            None
        );
        assert_eq!(
            classify_installed_mismatch(true, Some(Path::new("/kura-mcp")), "0.2.1", reads("0.2.0")),
            None
        );
    }

    // plutil 기반 번들 버전 읽기 스모크 테스트.
    #[test]
    fn bundle_version_smoke() {
        use std::path::Path;
        assert_eq!(bundle_short_version(Path::new("/no/such/App.app")), None);
        let installed = Path::new("/Applications/Kura.app");
        if installed.is_dir() {
            let v = bundle_short_version(installed).expect("설치된 앱은 버전이 읽혀야 한다");
            assert!(
                v.chars().next().is_some_and(|c| c.is_ascii_digit()),
                "버전 같지 않은 값: {v}"
            );
        }
    }

    // isEnabled가 명시적 false일 때만 비활성으로 판정한다.
    #[test]
    fn ext_disabled_detection() {
        assert!(ext_settings_disabled(r#"{"isEnabled": false}"#));
        assert!(!ext_settings_disabled(r#"{"isEnabled": true}"#));
        assert!(!ext_settings_disabled(r#"{}"#));
        assert!(!ext_settings_disabled(r#"{"isEnabled": "false"}"#));
        assert!(!ext_settings_disabled(""));
        assert!(!ext_settings_disabled("broken"));
    }

    // 사라진 경로·임시 위치·다른 번들의 kura-mcp 등록만 자가 복구 대상으로 판정한다.
    #[test]
    fn heal_only_dead_temp_or_other_bundle() {
        use std::path::Path;
        let ours = Path::new("/Applications/Kura.app/Contents/MacOS/kura-mcp");
        let alive = |_: &Path| true;
        let dead = |_: &Path| false;
        let not_temp = |_: &Path| false;
        let temp = |_: &Path| true;

        assert!(!should_heal(ours.to_str().unwrap(), ours, alive, not_temp));
        assert!(should_heal("/Users/a/Desktop/Kura.app/Contents/MacOS/kura-mcp", ours, dead, not_temp));
        assert!(should_heal("/Users/a/old/target/release/kura-mcp", ours, dead, not_temp));
        assert!(should_heal("/Volumes/Kura 0.4.3/Kura.app/Contents/MacOS/kura-mcp", ours, alive, temp));
        assert!(should_heal("/Users/a/Applications/Kura.app/Contents/MacOS/kura-mcp", ours, alive, not_temp));
        assert!(!should_heal("/Users/a/src/kura/target/debug/kura-mcp", ours, alive, not_temp));
        assert!(!should_heal("/usr/local/bin/my-kura-wrapper", ours, dead, not_temp));
        assert!(!should_heal("", ours, dead, not_temp));
    }

    // 실제 claude CLI의 add-json 재등록 시 args·env 보존을 검증한다(CLAUDE_CONFIG_DIR 격리, --test-threads=1 필요).
    #[test]
    #[ignore]
    fn reregister_json_real() {
        let Some(cli) = find_claude_cli() else {
            eprintln!("claude CLI 없음 — 건너뜀");
            return;
        };
        let dir = std::env::temp_dir().join(format!("kura-heal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("CLAUDE_CONFIG_DIR", &dir);
        let old = r#"{"type":"stdio","command":"/gone/Kura.app/Contents/MacOS/kura-mcp","args":["--x"],"env":{"KURA_X":"1"}}"#;
        let seeded = Command::new(&cli)
            .args(["mcp", "add-json", "--scope", "user", "kura", old])
            .output()
            .unwrap();
        assert!(seeded.status.success(), "{}", String::from_utf8_lossy(&seeded.stderr));
        let entry = registered_cli_entry().expect("심은 항목이 읽혀야 한다");
        let mut next = entry.clone();
        next["command"] = serde_json::Value::String("/Applications/Kura.app/Contents/MacOS/kura-mcp".into());
        if let Err(e) = reregister(&cli, AddWith::Json(next.to_string())) {
            panic!("{}", e.message);
        }
        let after = registered_cli_entry().expect("다시 등록된 항목");
        assert_eq!(after["command"], "/Applications/Kura.app/Contents/MacOS/kura-mcp");
        assert_eq!(after["env"]["KURA_X"], "1");
        assert_eq!(after["args"][0], "--x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 로컬 Claude 확장 디렉터리·설정 감지 스모크 테스트.
    #[test]
    fn desktop_ext_smoke() {
        match kura_ext_dir() {
            Some(dir) => {
                assert!(desktop_ext_installed());
                let id = dir.file_name().unwrap().to_string_lossy().into_owned();
                let settings = claude_support_dir()
                    .unwrap()
                    .join("Claude Extensions Settings")
                    .join(format!("{id}.json"));
                if let Ok(json) = std::fs::read_to_string(settings) {
                    assert_eq!(desktop_ext_disabled(), ext_settings_disabled(&json));
                }
            }
            None => assert!(!desktop_ext_disabled()),
        }
    }

    #[test]
    fn app_bundle_exe_detection() {
        use std::path::Path;
        assert!(is_app_bundle_exe(Path::new("/Applications/Kura.app/Contents/MacOS/kura")));
        assert!(!is_app_bundle_exe(Path::new("/a/target/debug/kura")));
        assert!(!is_app_bundle_exe(Path::new("/Applications/Kura.app/Contents/Resources/kura")));
        assert!(!is_app_bundle_exe(Path::new("/kura")));
    }

    // 셸 작은따옴표 이스케이프가 JSON과 내부 따옴표를 안전하게 감싸는지 검증한다.
    #[test]
    fn restore_command_quoting() {
        assert_eq!(
            shell_single_quote(r#"{"command":"/a/kura-mcp"}"#),
            r#"'{"command":"/a/kura-mcp"}'"#
        );
        assert_eq!(
            shell_single_quote("/Users/a/it's here/kura-mcp"),
            r#"'/Users/a/it'\''s here/kura-mcp'"#
        );
    }

    // statfs 기반 읽기 전용 볼륨 판정 스모크 테스트.
    #[test]
    fn volume_read_only_smoke() {
        use std::path::Path;
        assert!(!volume_is_read_only(Path::new("/Applications")));
        assert!(!volume_is_read_only(Path::new("/no/such/path/anywhere")));
    }
}
