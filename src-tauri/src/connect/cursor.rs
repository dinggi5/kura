// Cursor — `~/.cursor/mcp.json`의 `mcpServers.kura` 항목을 직접 편집한다.
// 다른 서버 항목·최상위 키는 그대로 두며, 시작 시 경로가 어긋난 기존 등록도 자가 복구한다.

use super::json_mcp::{self, JsonMcpSpec};
use super::process::mdfind_bundle_cached;
use super::{AiClient, ConnectError};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

pub(super) const ID: &str = "cursor";
const CURSOR_BUNDLE_ID: &str = "com.todesktop.230313mzl4w4u92";
const CONFIG_FILE: &str = "mcp.json";

static LOCK: Mutex<()> = Mutex::new(());
static MDFIND_CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

const SPEC: JsonMcpSpec = JsonMcpSpec {
    id: ID,
    name: "Cursor",
    file_label: CONFIG_FILE,
    lock: &LOCK,
};

pub(super) fn config_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".cursor"))
}

pub(super) fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join(CONFIG_FILE))
}

fn cursor_installed_inner(fresh: bool) -> bool {
    if config_dir().is_some_and(|d| d.is_dir())
        || PathBuf::from("/Applications/Cursor.app").is_dir()
        || dirs::home_dir().is_some_and(|h| h.join("Applications/Cursor.app").is_dir())
    {
        return true;
    }
    mdfind_bundle_cached(&MDFIND_CACHE, CURSOR_BUNDLE_ID, fresh)
}

/// Cursor 설치 여부를 확인한다(`~/.cursor`·표준 앱 폴더 우선, 미발견 시 `/usr/bin/mdfind` 2초 제한·30초 캐시).
pub(super) fn cursor_installed() -> bool {
    cursor_installed_inner(false)
}

pub(super) fn read_entry() -> Option<Value> {
    json_mcp::read_entry(&config_path()?)
}

#[cfg(test)]
pub(super) fn config_with_kura(old: &str, mcp: &Path) -> Result<String, String> {
    json_mcp::config_with_kura(old, mcp, ID, CONFIG_FILE)
}

#[cfg(test)]
pub(super) fn config_with_command(old: &str, mcp: &Path) -> Result<Option<String>, String> {
    json_mcp::config_with_command(old, mcp, CONFIG_FILE)
}

fn register(password: Option<String>) -> Result<(), ConnectError> {
    if !cursor_installed_inner(true) {
        return Err(json_mcp::missing_app_error("Cursor"));
    }
    let Some(path) = config_path() else {
        return Err(json_mcp::missing_app_error("Cursor"));
    };
    json_mcp::register(&SPEC, &path, password)
}

fn heal(ours: &Path) -> Option<String> {
    json_mcp::heal(&SPEC, &config_path()?, ours)
}

pub(super) struct Cursor;

impl AiClient for Cursor {
    fn id(&self) -> &'static str {
        ID
    }
    fn register_blocking(&self, password: Option<String>) -> Result<(), ConnectError> {
        register(password)
    }
    fn heal_blocking(&self, ours: &Path) -> Option<String> {
        heal(ours)
    }
}
