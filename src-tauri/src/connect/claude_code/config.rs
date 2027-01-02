// Claude Code `.claude.json` 읽기 — 사용자 범위 kura 항목 판독, 엄격 스냅숏, 비밀 가리기, 등록 JSON 조립.

use super::super::common::env_is_public;
use super::super::fsutil::read_to_string_limited;
use crate::i18n::tf;
use kura_shared::agent::AGENT_ENV;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// `.claude.json`은 대화 기록 등으로 커질 수 있어 넉넉히 잡되 상한은 둔다.
const CLAUDE_JSON_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// 사용자 범위 `mcpServers.kura` 항목 전체(command 없는 항목도 원복 대상이라 그대로 준다).
pub(in crate::connect) fn claude_json_kura_entry(json: &str) -> Option<Value> {
    serde_json::from_str::<Value>(json)
        .ok()?
        .get("mcpServers")?
        .get("kura")
        .cloned()
        .filter(|v| !v.is_null())
}

/// 사용자 범위 `mcpServers.kura`의 `command` 경로(프로젝트 범위는 그 폴더에서만 살아 제외한다).
pub(in crate::connect) fn claude_json_kura_command(json: &str) -> Option<String> {
    claude_json_kura_entry(json)?
        .get("command")?
        .as_str()
        .map(str::to_string)
}

/// `CLAUDE_CONFIG_DIR`을 우선 반영해 claude CLI가 읽는 `.claude.json` 경로를 반환한다.
fn claude_json_path() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = super::super::common::test_home::get() {
        return Some(dir.join(".claude.json"));
    }
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir).join(".claude.json"));
        }
    }
    super::super::common::home_dir().map(|h| h.join(".claude.json"))
}

fn read_claude_json() -> Option<String> {
    read_to_string_limited(&claude_json_path()?, CLAUDE_JSON_MAX_BYTES).ok()
}

/// 파일 본문에서 kura 항목을 엄격히 읽는다 — 깨진 JSON은 Err(스냅숏 없이 remove해 설정을 날리지 않게).
pub(in crate::connect) fn strict_entry_from(text: &str) -> Result<Option<Value>, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| {
        tf!(
            ".claude.json 형식이 손상돼 등록을 멈췄습니다: {e}",
            ".claude.json is malformed, so registration was stopped: {e}"
        )
    })?;
    Ok(root
        .get("mcpServers")
        .and_then(|s| s.get("kura"))
        .cloned()
        .filter(|v| !v.is_null()))
}

/// 실제 `.claude.json`의 kura 항목을 엄격히 읽는다(파일 없음은 None, 읽기 실패·손상은 Err).
pub(super) fn read_claude_entry_strict() -> Result<Option<Value>, String> {
    let Some(path) = claude_json_path() else {
        return Ok(None);
    };
    match read_to_string_limited(&path, CLAUDE_JSON_MAX_BYTES) {
        Ok(t) => strict_entry_from(&t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(tf!(
            ".claude.json 을 읽지 못해 등록을 멈췄습니다: {e}",
            "Couldn't read .claude.json, so registration was stopped: {e}"
        )),
    }
}

/// 화면·셸 기록에 남는 복구 명령에서 비밀(공개 설정 외 env · HTTP `headers` · 토큰이 섞인 URL)을 가린다.
/// 하나라도 가렸으면 true.
pub(in crate::connect) fn redact_entry_secrets(entry: &Value) -> (Value, bool) {
    let mut copy = entry.clone();
    let mut redacted = false;
    if let Some(env) = copy.get_mut("env").and_then(Value::as_object_mut) {
        for (k, v) in env.iter_mut() {
            if !env_is_public(k) {
                *v = Value::String("<REDACTED>".into());
                redacted = true;
            }
        }
    }
    if let Some(headers) = copy.get_mut("headers").and_then(Value::as_object_mut) {
        for (_, v) in headers.iter_mut() {
            *v = Value::String("<REDACTED>".into());
            redacted = true;
        }
    }
    for key in ["url", "serverUrl"] {
        if let Some(s) = copy.get(key).and_then(Value::as_str) {
            if s.contains('@') || s.contains('?') {
                copy[key] = Value::String("<REDACTED_URL>".into());
                redacted = true;
            }
        }
    }
    (copy, redacted)
}

pub(in crate::connect) fn registered_cli_command() -> Option<String> {
    read_claude_json().and_then(|s| claude_json_kura_command(&s))
}

pub(in crate::connect) fn registered_cli_entry() -> Option<Value> {
    read_claude_json().and_then(|s| claude_json_kura_entry(&s))
}

/// Windows 터미널용 복구 명령. JSON 인자의 따옴표는 PowerShell과 명령 프롬프트가 서로 다르게 벗기므로
/// stdio 항목은 `mcp add`로 풀어 쓴다. 풀어 쓸 수 없는 모양(http·비안전 문자 등)이면 None.
#[cfg(any(windows, test))]
pub(in crate::connect) fn windows_add_command(head: &str, entry: &Value) -> Option<String> {
    use super::super::quote::windows_quote;
    if !matches!(entry.get("type").and_then(Value::as_str), None | Some("stdio")) {
        return None;
    }
    let mut cmd = format!("{head} mcp add");
    if let Some(env) = entry.get("env").and_then(Value::as_object) {
        for (k, v) in env {
            if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return None;
            }
            let quoted = windows_quote(&format!("{k}={}", v.as_str()?))?;
            cmd.push_str(&format!(" -e {quoted}"));
        }
    }
    // 여러 값을 받는 `-e` 뒤에 다른 옵션을 두어야 `--`를 넘기지 않는 실행기에서도 이름과 경로가 섞이지 않는다.
    cmd.push_str(" --scope user kura -- ");
    cmd.push_str(&windows_quote(entry.get("command")?.as_str()?)?);
    if let Some(args) = entry.get("args").and_then(Value::as_array) {
        for arg in args {
            cmd.push_str(&format!(" {}", windows_quote(arg.as_str()?)?));
        }
    }
    Some(cmd)
}

/// `mcp add`로 옮길 수 없는 칸이 항목에 있는지 확인한다(있으면 원본을 따로 저장해야 한다).
#[cfg(any(windows, test))]
pub(in crate::connect) fn has_extra_fields(entry: &Value) -> bool {
    entry
        .as_object()
        .is_some_and(|o| o.keys().any(|k| !matches!(k.as_str(), "type" | "command" | "args" | "env")))
}

/// Claude Code 등록 JSON — 옛 항목의 env(사용자가 붙인 값)는 두고 `KURA_AGENT`만 넣는다.
pub(in crate::connect) fn claude_entry_json(mcp: &Path, old: Option<&Value>) -> String {
    let mut env = old
        .and_then(|e| e.get("env"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    env.insert(AGENT_ENV.into(), Value::String(super::ID.into()));
    json!({
        "type": "stdio",
        "command": mcp.to_string_lossy(),
        "args": [],
        "env": env,
    })
    .to_string()
}
