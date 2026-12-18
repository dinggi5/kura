// Codex `config.toml` 판독 — `[mcp_servers.kura]`의 command·env를 TOML 파서로 읽는다.
// 표 머리·인라인 표·점 표기 키(`env.KURA_AGENT = …`)를 모두 같은 구조로 본다.

use kura_shared::agent::AGENT_ENV;
use toml_edit::{DocumentMut, Item, TableLike};

pub(in crate::connect) const CODEX_TOML_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// `[mcp_servers.kura]` 판독 결과.
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::connect) struct CodexEntry {
    /// 항목이 있으나 command가 문자열이 아니면 None.
    pub(in crate::connect) command: Option<String>,
    /// `KURA_AGENT = "codex"`가 있다.
    pub(in crate::connect) keyed: bool,
    /// `KURA_AGENT` 외 env(문자열 값만, 키 순서 유지).
    pub(in crate::connect) extra_env: Vec<(String, String)>,
    /// CLI 재등록으로 옮길 수 없는 칸(args·timeout 등)이나 env가 있다 — 자가 복구는 이런 항목을 건드리지 않는다.
    pub(in crate::connect) lossy: bool,
}

/// 본문에서 kura 항목을 읽는다. TOML이 깨졌으면 Err, 항목이 없으면 Ok(None).
/// `mcp_servers.kura`가 표가 아니면 command 없는 항목으로 본다(호출부가 안전을 위해 등록을 멈춘다).
pub(in crate::connect) fn parse_codex_entry(text: &str) -> Result<Option<CodexEntry>, String> {
    let doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let Some(item) = doc
        .get("mcp_servers")
        .and_then(Item::as_table_like)
        .and_then(|s| s.get("kura"))
    else {
        return Ok(None);
    };
    let Some(t) = item.as_table_like() else {
        return Ok(Some(CodexEntry::default()));
    };
    Ok(Some(entry_from(t)))
}

fn entry_from(t: &dyn TableLike) -> CodexEntry {
    let command = t.get("command").and_then(Item::as_str).map(str::to_string);
    let mut keyed = false;
    let mut extra_env = Vec::new();
    let mut lossy = t.iter().any(|(k, v)| match k {
        "command" | "env" => false,
        "args" => v.as_array().is_none_or(|a| !a.is_empty()),
        _ => true,
    });
    match t.get("env") {
        None => {}
        Some(env) => match env.as_table_like() {
            None => lossy = true,
            Some(env) => {
                for (k, v) in env.iter() {
                    match v.as_str() {
                        Some(v) if k == AGENT_ENV => keyed = v == super::ID,
                        Some(v) if env_key_ok(k) => extra_env.push((k.to_string(), v.to_string())),
                        _ => lossy = true,
                    }
                }
            }
        },
    }
    CodexEntry {
        command,
        keyed,
        extra_env,
        lossy,
    }
}

/// `--env K=V` 인자로 넘겨도 안전한 키만 받는다.
fn env_key_ok(k: &str) -> bool {
    !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 상태 표시용 판독(깨진 파일·항목 없음은 None).
pub(in crate::connect) fn codex_entry_lenient(text: &str) -> Option<CodexEntry> {
    parse_codex_entry(text).ok().flatten()
}
