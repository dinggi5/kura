// AI 연결 로컬 감지 — 임시 실행 위치·설치본 버전·Claude 데스크톱 확장·Claude Code CLI 설정 검사.

use super::CLAUDE_DESKTOP_BUNDLE_ID;
use std::path::PathBuf;
use std::process::Command;

/// 임시 실행 위치(App Translocation 또는 읽기 전용 /Volumes 마운트)인지 판정한다.
/// 외장 디스크의 정상 설치를 배제하지 않도록 /Volumes는 읽기 전용 볼륨만 임시로 간주한다.
pub(super) fn classify_temp_location(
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
pub(super) fn volume_is_read_only(p: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(c.as_ptr(), &mut fs) };
    rc == 0 && (fs.f_flags & libc::MNT_RDONLY as u32) != 0
}

pub(super) fn path_is_temp_location(p: &std::path::Path) -> bool {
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
pub(super) fn registerable_mcp_path() -> (Option<PathBuf>, bool) {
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
pub(super) fn bundle_short_version(app: &std::path::Path) -> Option<String> {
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
pub(super) fn classify_installed_mismatch(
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
pub(super) fn desktop_installed() -> bool {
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
pub(super) fn manifest_is_kura(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|n| n == "kura"))
        .unwrap_or(false)
}

pub(super) fn claude_support_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join("Library/Application Support/Claude"))
}

/// Claude 데스크톱 확장 폴더에서 kura 확장 디렉터리를 찾는다.
pub(super) fn kura_ext_dir() -> Option<PathBuf> {
    let entries = std::fs::read_dir(claude_support_dir()?.join("Claude Extensions")).ok()?;
    entries.flatten().map(|e| e.path()).find(|p| {
        std::fs::read_to_string(p.join("manifest.json"))
            .map(|s| manifest_is_kura(&s))
            .unwrap_or(false)
    })
}

pub(super) fn desktop_ext_installed() -> bool {
    kura_ext_dir().is_some()
}

/// 확장 설정 JSON에서 `isEnabled`가 명시적으로 `false`인지 확인한다(파싱 실패 시 false).
pub(super) fn ext_settings_disabled(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("isEnabled").and_then(|b| b.as_bool()))
        == Some(false)
}

/// kura 확장이 설치돼 있으나 설정에서 비활성화돼 있는지 확인한다.
pub(super) fn desktop_ext_disabled() -> bool {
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
pub(super) fn find_claude_cli() -> Option<PathBuf> {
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
pub(super) fn claude_json_kura_entry(json: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()?
        .get("mcpServers")?
        .get("kura")
        .cloned()
        .filter(|v| !v.is_null())
}

/// 사용자 범위 `mcpServers.kura`의 `command` 경로를 반환한다(프로젝트 범위는 제외).
pub(super) fn claude_json_kura_command(json: &str) -> Option<String> {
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

pub(super) fn registered_cli_command() -> Option<String> {
    read_claude_json().and_then(|s| claude_json_kura_command(&s))
}

pub(super) fn registered_cli_entry() -> Option<serde_json::Value> {
    read_claude_json().and_then(|s| claude_json_kura_entry(&s))
}
