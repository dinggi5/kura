// Claude 데스크톱 확장(kura.mcpb) 감지 및 키 준비·확장 설치 실행.

use super::common::{bare, try_guard};
use super::fsutil::read_to_string_limited;
use super::process::mdfind_bundle_cached;
use super::ConnectError;
use crate::i18n::{tf, ts};
use kura_shared::agent::AGENT_ENV;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Instant;

pub(super) const ID: &str = "claude-desktop";
/// Claude 데스크톱 번들 ID(`open -b`로 지정해 .mcpb 기본 핸들러 변경 환경에서도 Claude로 연다).
pub(super) const CLAUDE_DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";
const MANIFEST_MAX_BYTES: u64 = 256 * 1024;

static LOCK: Mutex<()> = Mutex::new(());
static MDFIND_CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

fn desktop_installed_inner(fresh: bool) -> bool {
    if PathBuf::from("/Applications/Claude.app").is_dir()
        || dirs::home_dir().is_some_and(|h| h.join("Applications/Claude.app").is_dir())
    {
        return true;
    }
    mdfind_bundle_cached(&MDFIND_CACHE, CLAUDE_DESKTOP_BUNDLE_ID, fresh)
}

/// Claude 데스크톱 설치 여부를 확인한다(표준 폴더 우선, 미발견 시 `/usr/bin/mdfind` 2초 제한·30초 캐시).
pub(super) fn desktop_installed() -> bool {
    desktop_installed_inner(false)
}

/// 확장 manifest JSON의 name이 `"kura"`인지 확인한다.
pub(super) fn manifest_is_kura(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|n| n == "kura"))
        .unwrap_or(false)
}

/// 확장 manifest JSON의 `server.mcp_config.env.KURA_AGENT`가 `"claude-desktop"`인지 확인한다.
pub(super) fn manifest_has_agent(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| {
            v.get("server")?
                .get("mcp_config")?
                .get("env")?
                .get(AGENT_ENV)?
                .as_str()
                .map(|s| s == ID)
        })
        .unwrap_or(false)
}

pub(super) fn claude_support_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join("Library/Application Support/Claude"))
}

/// Claude 데스크톱 확장 폴더에서 kura 확장 디렉터리와 manifest 원문을 찾는다.
fn kura_ext_with_manifest() -> Option<(PathBuf, String)> {
    let entries = std::fs::read_dir(claude_support_dir()?.join("Claude Extensions")).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if let Ok(json) = read_to_string_limited(&dir.join("manifest.json"), MANIFEST_MAX_BYTES) {
            if manifest_is_kura(&json) {
                return Some((dir, json));
            }
        }
    }
    None
}

/// Claude 데스크톱 확장 폴더에서 kura 확장 디렉터리를 찾는다.
#[cfg(test)]
pub(super) fn kura_ext_dir() -> Option<PathBuf> {
    kura_ext_with_manifest().map(|(dir, _)| dir)
}

#[cfg(test)]
pub(super) fn desktop_ext_installed() -> bool {
    kura_ext_with_manifest().is_some()
}

/// 확장 설정 JSON에서 `isEnabled`가 명시적으로 `false`인지 확인한다(파싱 실패 시 false).
pub(super) fn ext_settings_disabled(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("isEnabled").and_then(|b| b.as_bool()))
        == Some(false)
}

fn ext_disabled_for(dir: &Path) -> bool {
    let (Some(support), Some(id)) = (claude_support_dir(), dir.file_name()) else {
        return false;
    };
    let mut name = id.to_os_string();
    name.push(".json");
    std::fs::read_to_string(support.join("Claude Extensions Settings").join(name))
        .map(|s| ext_settings_disabled(&s))
        .unwrap_or(false)
}

#[cfg(test)]
pub(super) fn desktop_ext_disabled() -> bool {
    kura_ext_with_manifest().is_some_and(|(dir, _)| ext_disabled_for(&dir))
}

pub(super) struct DesktopExtStatus {
    pub(super) installed: bool,
    pub(super) disabled: bool,
    pub(super) keyed: bool,
}

/// 설치된 Kura 확장의 설치·비활성·에이전트 키 연결 여부를 한 번의 스캔으로 판독한다.
pub(super) fn desktop_ext_status() -> DesktopExtStatus {
    let Some((dir, manifest)) = kura_ext_with_manifest() else {
        return DesktopExtStatus {
            installed: false,
            disabled: false,
            keyed: false,
        };
    };
    DesktopExtStatus {
        installed: true,
        disabled: ext_disabled_for(&dir),
        keyed: manifest_has_agent(&manifest),
    }
}

/// 확장이 설치돼 있고 꺼져 있지 않은지 확인한다.
pub(super) fn desktop_ext_active() -> bool {
    let ext = desktop_ext_status();
    ext.installed && !ext.disabled
}

/// 앱·동봉 확장 존재를 먼저 확인한 뒤 `claude-desktop` 키를 준비하고 Claude 데스크톱으로 `kura.mcpb`를 연다.
pub(super) fn connect_blocking(
    app: &tauri::AppHandle,
    password: Option<String>,
) -> Result<(), ConnectError> {
    use tauri::path::BaseDirectory;
    use tauri::Manager;
    if !desktop_installed_inner(true) {
        return Err(bare(
            ts!(
                "Claude 데스크톱이 설치돼 있지 않습니다. claude.ai/download 에서 먼저 설치하십시오.",
                "The Claude desktop app isn't installed. Get it from claude.ai/download first."
            )
            .into(),
        ));
    }
    let mcpb = app
        .path()
        .resolve("kura.mcpb", BaseDirectory::Resource)
        .map_err(|e| {
            bare(tf!(
                "동봉된 확장을 찾지 못했습니다: {e}",
                "Couldn't find the bundled extension: {e}"
            ))
        })?;
    if !mcpb.is_file() {
        return Err(bare(
            ts!(
                "동봉된 확장(kura.mcpb)이 이 빌드에 없습니다. 앱을 다시 설치해 보십시오.",
                "This build has no bundled extension (kura.mcpb). Try reinstalling the app."
            )
            .into(),
        ));
    }
    let _g = try_guard(&LOCK)?;
    // 키 생성·등록에 실패하면 설치 창을 열지 않는다.
    crate::agents::ensure_key(ID, password).map_err(bare)?;
    // PATH 오염을 피하기 위해 /usr/bin/open 절대 경로를 사용한다.
    let out = Command::new("/usr/bin/open")
        .args(["-b", CLAUDE_DESKTOP_BUNDLE_ID])
        .arg(&mcpb)
        .output()
        .map_err(|e| {
            bare(tf!(
                "Claude 데스크톱을 열지 못했습니다: {e}",
                "Couldn't open the Claude desktop app: {e}"
            ))
        })?;
    if !out.status.success() {
        return Err(bare(tf!(
            "Claude 데스크톱을 열지 못했습니다: {}",
            "Couldn't open the Claude desktop app: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}
