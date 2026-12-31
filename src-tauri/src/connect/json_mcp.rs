// JSON 설정 파일(`mcpServers.kura`) 기반 MCP 클라이언트 공용 읽기·편집·CAS 쓰기·자가 복구.
// Antigravity(`~/.gemini/config/mcp_config.json`)와 Cursor(`~/.cursor/mcp.json`)가 공유한다.

use super::common::{bare, path_is_temp_location, require_mcp, should_heal, try_guard};
use super::fsutil::{read_limited, resolve_target_path, write_replace_checked};
use super::ConnectError;
use crate::i18n::tf;
use kura_shared::agent::AGENT_ENV;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;

const CONFIG_MAX_BYTES: u64 = 1024 * 1024;

pub(super) struct JsonMcpSpec {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) file_label: &'static str,
    pub(super) lock: &'static Mutex<()>,
}

pub(super) fn kura_entry(root: &Value) -> Option<Value> {
    root.get("mcpServers")?
        .get("kura")
        .cloned()
        .filter(|v| !v.is_null())
}

pub(super) fn read_entry(path: &Path) -> Option<Value> {
    read_limited(path, CONFIG_MAX_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| kura_entry(&v))
}

/// 본문을 파싱해 루트와 `mcpServers`가 객체인지 확인한다(빈 파일은 빈 설정).
/// 모양이 다르면 남의 설정을 날리지 않도록 덮어쓰지 않고 거절한다.
fn parse_root(old: &str, file_label: &str) -> Result<Value, String> {
    let root: Value = if old.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(old).map_err(|e| {
            tf!(
                "{file_label} 을 읽지 못했습니다: {e}",
                "Couldn't parse {file_label}: {e}"
            )
        })?
    };
    let Some(obj) = root.as_object() else {
        return Err(tf!(
            "{file_label} 의 모양이 예상과 다릅니다(객체가 아님).",
            "{file_label} isn't a JSON object."
        ));
    };
    if obj.get("mcpServers").is_some_and(|s| !s.is_object()) {
        return Err(tf!(
            "{file_label} 의 mcpServers 가 객체가 아닙니다.",
            "mcpServers in {file_label} isn't an object."
        ));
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
pub(super) fn config_with_kura(
    old: &str,
    mcp: &Path,
    agent_id: &str,
    file_label: &str,
) -> Result<String, String> {
    let mut root = parse_root(old, file_label)?;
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
    env.insert(AGENT_ENV.into(), Value::String(agent_id.into()));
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
pub(super) fn config_with_command(
    old: &str,
    mcp: &Path,
    file_label: &str,
) -> Result<Option<String>, String> {
    let mut root = parse_root(old, file_label)?;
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

fn read_config(real: &Path, file_label: &str) -> Result<(Option<Vec<u8>>, String), String> {
    match read_limited(real, CONFIG_MAX_BYTES) {
        Ok(b) => {
            let text = String::from_utf8(b.clone()).map_err(|e| {
                tf!(
                    "{file_label} 을 읽지 못했습니다: {e}",
                    "Couldn't read {file_label}: {e}"
                )
            })?;
            Ok((Some(b), text))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, String::new())),
        Err(e) => Err(tf!(
            "{file_label} 을 읽지 못했습니다: {e}",
            "Couldn't read {file_label}: {e}"
        )),
    }
}

fn write_config(
    real: &Path,
    old: Option<&[u8]>,
    next: &str,
    file_label: &str,
) -> Result<(), String> {
    write_replace_checked(real, old, next).map_err(|e| {
        tf!(
            "{file_label} 을 쓰지 못했습니다: {e}",
            "Couldn't write {file_label}: {e}"
        )
    })
}

pub(super) fn register(
    spec: &JsonMcpSpec,
    path: &Path,
    password: Option<String>,
) -> Result<(), ConnectError> {
    let mcp = require_mcp()?;
    let _g = try_guard(spec.lock)?;
    let real = resolve_target_path(path);
    let (old_bytes, old) = read_config(&real, spec.file_label).map_err(bare)?;
    let next = config_with_kura(&old, &mcp, spec.id, spec.file_label).map_err(bare)?;
    // 키 발급이 실패하면 설정 파일은 건드리지 않는다.
    crate::agents::ensure_key(spec.id, password).map_err(bare)?;
    write_config(&real, old_bytes.as_deref(), &next, spec.file_label).map_err(bare)
}

pub(super) fn heal(spec: &JsonMcpSpec, path: &Path, ours: &Path) -> Option<String> {
    let _g = spec.lock.lock().unwrap_or_else(|e| e.into_inner());
    let real = resolve_target_path(path);
    let (old_bytes, old) = read_config(&real, spec.file_label).ok()?;
    let old_bytes = old_bytes?;
    let root: Value = serde_json::from_str(&old).ok()?;
    let cmd = kura_entry(&root)?.get("command")?.as_str()?.to_string();
    if !should_heal(&cmd, ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    let next = config_with_command(&old, ours, spec.file_label).ok()??;
    Some(match write_config(&real, Some(&old_bytes), &next, spec.file_label) {
        Ok(()) => format!(
            "{} 등록을 이 앱으로 고쳤습니다: {cmd} → {}",
            spec.name,
            ours.display()
        ),
        Err(e) => format!("{} 등록 고치기 실패: {e}", spec.name),
    })
}

pub(super) fn missing_app_error(name: &str) -> ConnectError {
    let (ko, en) = if cfg!(windows) { ("PC", "PC") } else { ("맥", "Mac") };
    bare(tf!(
        "이 {ko}에서 {name} 를 찾지 못했습니다.",
        "Couldn't find {name} on this {en}."
    ))
}
