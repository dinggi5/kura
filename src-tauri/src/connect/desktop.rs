// Claude 데스크톱 확장(kura.mcpb) 감지 — 앱 설치·확장 설치·비활성화 여부.

use std::path::PathBuf;
use std::process::Command;

/// Claude 데스크톱 번들 ID(`open -b`로 지정해 .mcpb 기본 핸들러 변경 환경에서도 Claude로 연다).
pub(super) const CLAUDE_DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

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

/// 확장이 설치돼 있고 꺼져 있지 않은지 확인한다.
pub(super) fn desktop_ext_active() -> bool {
    desktop_ext_installed() && !desktop_ext_disabled()
}
