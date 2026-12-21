// Antigravity — `~/.gemini/config/mcp_config.json`의 `mcpServers.kura` 항목을 직접 편집한다.
// CLI가 없어 파일을 고치며, 다른 서버 항목·최상위 키는 그대로 둔다. 실행 중인 Antigravity는 다시 시작해야 읽는다.

use super::common::{bare, path_is_temp_location, require_mcp, should_heal, try_guard};
use super::fsutil::{read_limited, resolve_target_path, write_replace_checked};
use super::{AiClient, ConnectError};
use crate::i18n::{tf, ts};
use kura_shared::agent::AGENT_ENV;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(super) const ID: &str = "antigravity";
const CONFIG_FILE: &str = "mcp_config.json";
const CONFIG_MAX_BYTES: u64 = 1024 * 1024;

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn config_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".gemini").join("config"))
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
    let entry = read_limited(&dir.join(CONFIG_FILE), CONFIG_MAX_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| kura_entry(&v));
    AgEntry {
        installed: dir.is_dir(),
        entry,
    }
}

fn kura_entry(root: &Value) -> Option<Value> {
    root.get("mcpServers")?
        .get("kura")
        .cloned()
        .filter(|v| !v.is_null())
}

/// 본문을 파싱해 루트와 `mcpServers`가 객체인지 확인한다(빈 파일은 빈 설정).
/// 모양이 다르면 남의 설정을 날리지 않도록 덮어쓰지 않고 거절한다.
fn parse_root(old: &str) -> Result<Value, String> {
    let root: Value = if old.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(old).map_err(|e| {
            tf!(
                "mcp_config.json 을 읽지 못했습니다: {e}",
                "Couldn't parse mcp_config.json: {e}"
            )
        })?
    };
    let Some(obj) = root.as_object() else {
        return Err(ts!(
            "mcp_config.json 의 모양이 예상과 다릅니다(객체가 아님).",
            "mcp_config.json isn't a JSON object."
        )
        .into());
    };
    if obj.get("mcpServers").is_some_and(|s| !s.is_object()) {
        return Err(ts!(
            "mcp_config.json 의 mcpServers 가 객체가 아닙니다.",
            "mcpServers in mcp_config.json isn't an object."
        )
        .into());
    }
    Ok(root)
}

fn servers_mut(root: &mut Value) -> &mut serde_json::Map<String, Value> {
    let obj = root
        .as_object_mut()
        .expect("parse_root가 객체임을 확인했다");
    obj.entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("parse_root가 객체임을 확인했다")
}

/// kura 등록을 넣은 새 본문. 옛 항목의 다른 칸(disabled·timeout 등)과 env는 두고
/// `command`, `args: []`, `env.KURA_AGENT`만 갱신한다.
pub(super) fn config_with_kura(old: &str, mcp: &Path) -> Result<String, String> {
    let mut root = parse_root(old)?;
    let servers = servers_mut(&mut root);
    let mut entry = servers
        .get("kura")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut env = entry
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    env.insert(AGENT_ENV.into(), Value::String(ID.into()));
    entry.insert(
        "command".into(),
        Value::String(mcp.to_string_lossy().into_owned()),
    );
    entry.insert("args".into(), json!([]));
    entry.insert("env".into(), Value::Object(env));
    servers.insert("kura".into(), Value::Object(entry));
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

/// 자가 복구용 새 본문 — 기존 kura 항목의 `command`만 바꾼다(항목이 없으면 None).
pub(super) fn config_with_command(old: &str, mcp: &Path) -> Result<Option<String>, String> {
    let mut root = parse_root(old)?;
    let servers = servers_mut(&mut root);
    let Some(entry) = servers.get_mut("kura").and_then(Value::as_object_mut) else {
        return Ok(None);
    };
    entry.insert(
        "command".into(),
        Value::String(mcp.to_string_lossy().into_owned()),
    );
    serde_json::to_string_pretty(&root)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// 설정 파일을 읽는다(없으면 None, 크기 초과·UTF-8 아님은 오류).
fn read_config(real: &Path) -> Result<(Option<Vec<u8>>, String), String> {
    match read_limited(real, CONFIG_MAX_BYTES) {
        Ok(b) => {
            let text = String::from_utf8(b.clone()).map_err(|e| {
                tf!(
                    "mcp_config.json 을 읽지 못했습니다: {e}",
                    "Couldn't read mcp_config.json: {e}"
                )
            })?;
            Ok((Some(b), text))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, String::new())),
        Err(e) => Err(tf!(
            "mcp_config.json 을 읽지 못했습니다: {e}",
            "Couldn't read mcp_config.json: {e}"
        )),
    }
}

fn write_config(real: &Path, old: Option<&[u8]>, next: &str) -> Result<(), String> {
    write_replace_checked(real, old, next).map_err(|e| {
        tf!(
            "mcp_config.json 을 쓰지 못했습니다: {e}",
            "Couldn't write mcp_config.json: {e}"
        )
    })
}

fn register(password: Option<String>) -> Result<(), ConnectError> {
    let mcp = require_mcp()?;
    let Some(path) = config_dir()
        .filter(|d| d.is_dir())
        .map(|d| d.join(CONFIG_FILE))
    else {
        return Err(bare(
            ts!(
                "이 맥에서 Antigravity 를 찾지 못했습니다.",
                "Couldn't find Antigravity on this Mac."
            )
            .into(),
        ));
    };
    let _g = try_guard(&LOCK)?;
    let real = resolve_target_path(&path);
    let (old_bytes, old) = read_config(&real).map_err(bare)?;
    let next = config_with_kura(&old, &mcp).map_err(bare)?;
    // 키 발급이 실패하면 설정 파일은 건드리지 않는다.
    crate::agents::ensure_key(ID, password).map_err(bare)?;
    write_config(&real, old_bytes.as_deref(), &next).map_err(bare)
}

fn heal(ours: &Path) -> Option<String> {
    let path = config_path()?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let real = resolve_target_path(&path);
    let (old_bytes, old) = read_config(&real).ok()?;
    let old_bytes = old_bytes?;
    let root: Value = serde_json::from_str(&old).ok()?;
    let cmd = kura_entry(&root)?.get("command")?.as_str()?.to_string();
    if !should_heal(&cmd, ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    let next = config_with_command(&old, ours).ok()??;
    Some(match write_config(&real, Some(&old_bytes), &next) {
        Ok(()) => format!(
            "Antigravity 등록을 이 앱으로 고쳤습니다: {cmd} → {}",
            ours.display()
        ),
        Err(e) => format!("Antigravity 등록 고치기 실패: {e}"),
    })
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
