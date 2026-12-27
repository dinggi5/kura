// Antigravity — `~/.gemini/config/mcp_config.json`의 `mcpServers.kura` 항목을 직접 편집한다.
// CLI가 없어 파일을 고치며, 다른 서버 항목·최상위 키는 그대로 둔다. 실행 중인 Antigravity는 다시 시작해야 읽는다.

use super::json_mcp::{self, JsonMcpSpec};
use super::{AiClient, ConnectError};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) const ID: &str = "antigravity";
const CONFIG_FILE: &str = "mcp_config.json";

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

const SPEC: JsonMcpSpec = JsonMcpSpec {
    id: ID,
    name: "Antigravity",
    file_label: CONFIG_FILE,
    lock: &LOCK,
};

pub(super) fn config_dir() -> Option<PathBuf> {
    super::common::home_dir().map(|h| h.join(".gemini").join("config"))
}

pub(super) fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join(CONFIG_FILE))
}

/// 설치 여부(설정 폴더 존재)와 현재 kura 항목.
pub(super) struct AgEntry {
    pub(super) installed: bool,
    pub(super) entry: Option<Value>,
}

pub(super) fn read_entry() -> AgEntry {
    let Some(dir) = config_dir() else {
        return AgEntry {
            installed: false,
            entry: None,
        };
    };
    AgEntry {
        installed: dir.is_dir(),
        entry: json_mcp::read_entry(&dir.join(CONFIG_FILE)),
    }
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
    let Some(path) = config_dir()
        .filter(|d| d.is_dir())
        .map(|d| d.join(CONFIG_FILE))
    else {
        return Err(json_mcp::missing_app_error("Antigravity"));
    };
    json_mcp::register(&SPEC, &path, password)
}

fn heal(ours: &Path) -> Option<String> {
    json_mcp::heal(&SPEC, &config_path()?, ours)
}

pub(super) struct Antigravity;

impl AiClient for Antigravity {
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
