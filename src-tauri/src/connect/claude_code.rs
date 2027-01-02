// Claude Code — claude CLI 탐색, 사용자 범위 멱등 재등록(실패 시 원복·복구 명령), 시작 시 경로 자가 복구.

mod config;

#[cfg(test)]
pub(super) use config::{
    claude_entry_json, claude_json_kura_command, claude_json_kura_entry, redact_entry_secrets,
    has_extra_fields, strict_entry_from, windows_add_command,
};
pub(super) use config::{registered_cli_command, registered_cli_entry};

#[cfg(not(windows))]
use super::common::dirs_by_version_desc;
use super::common::{
    bare, missing_cli_message, path_is_temp_location, require_mcp, should_heal, try_guard,
};
use super::fsutil::is_trusted_executable;
#[cfg(not(windows))]
use super::process::CLAUDE_DESKTOP_CODE_DIR;
use super::process::{build_cli_command, cli_cmd_head, output_within};
#[cfg(not(windows))]
use super::quote::shell_single_quote;
#[cfg(windows)]
use super::windows::{cli_candidates, UserDirs};
use super::{AiClient, ConnectError};
use crate::i18n::{tf, ts};
use config::{
    claude_entry_json as entry_json, read_claude_entry_strict, redact_entry_secrets as redact,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) const ID: &str = "claude-code";
const CLI_TIMEOUT_SECS: u64 = 30;

/// claude 등록 고치기는 한 번에 하나 — 시작 시 자가 복구와 사람이 누른 연결이 겹치면 remove→add가 엇갈린다.
static REREGISTER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// claude CLI를 찾는다. GUI 앱의 PATH는 로그인 셸과 달라 알려진 설치 위치를 먼저 본다.
pub(super) fn find_claude_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates = claude_candidates(&UserDirs::current(), std::env::var_os("PATH"));
    #[cfg(not(windows))]
    let candidates = claude_candidates(dirs::home_dir().as_deref(), std::env::var_os("PATH"));
    candidates
        .into_iter()
        .find(|p| is_trusted_executable(p))
}

/// 찾는 순서: 따로 설치한 CLI(`~/.local/bin` · 구 로컬 · nvm 최신 버전 · Homebrew · PATH)가 먼저, Claude 데스크톱 내장본은 맨 끝.
/// 내장본은 업데이트 때 옛 폴더가 지워지기도 해 최신 버전 폴더부터 본다.
#[cfg(not(windows))]
pub(super) fn claude_candidates(
    home: Option<&Path>,
    path: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        out.push(home.join(".local/bin/claude"));
        out.push(home.join(".claude/local/claude"));
        out.extend(
            dirs_by_version_desc(&home.join(".nvm/versions/node"))
                .into_iter()
                .map(|v| v.join("bin/claude")),
        );
    }
    out.push(PathBuf::from("/opt/homebrew/bin/claude"));
    out.push(PathBuf::from("/usr/local/bin/claude"));
    if let Some(path) = path {
        out.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join("claude")),
        );
    }
    if let Some(home) = home {
        for ver in dirs_by_version_desc(&home.join(CLAUDE_DESKTOP_CODE_DIR)) {
            // 지금 모양: <버전>/<해시>/claude.app/Contents/MacOS/claude
            if let Ok(rd) = std::fs::read_dir(&ver) {
                let mut hashes: Vec<PathBuf> =
                    rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
                hashes.sort();
                out.extend(
                    hashes
                        .into_iter()
                        .map(|h| h.join("claude.app/Contents/MacOS/claude")),
                );
            }
            // 옛 모양: <버전>/claude
            out.push(ver.join("claude"));
        }
    }
    out
}

/// Windows Claude Code CLI 후보 — 공식 설치 스크립트 위치(`%USERPROFILE%\.local\bin`)를 먼저 본다.
#[cfg(windows)]
pub(super) fn claude_candidates(
    dirs: &UserDirs,
    path: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let native = [
        dirs.home.as_ref().map(|h| h.join(r".local\bin")),
        dirs.home.as_ref().map(|h| h.join(r".claude\local")),
        dirs.local.as_ref().map(|l| l.join(r"Programs\claude")),
    ];
    cli_candidates("claude", dirs, &native, path)
}

fn run(cli: &Path, args: &[&str], extra: Option<&str>) -> std::io::Result<std::process::Output> {
    // npm·nvm 설치본은 `#!/usr/bin/env node` 래퍼라 macOS `.app`의 최소 PATH로는 node를 찾지 못한다.
    let mut cmd = build_cli_command(cli, true);
    cmd.args(args);
    if let Some(a) = extra {
        cmd.arg(a);
    }
    output_within(cmd, CLI_TIMEOUT_SECS)
}

/// 복구 명령과, 명령만으로는 원본을 다 살리지 못하는지 여부 — 비밀 env는 가린 JSON으로 만든다.
pub(super) fn restore_command(cli: &Path, entry: &Value) -> (Option<String>, bool) {
    let (safe, redacted) = redact(entry);
    #[cfg(windows)]
    {
        let cmd = cli_cmd_head(cli, "claude")
            .and_then(|head| config::windows_add_command(&head, &safe));
        let incomplete = redacted || cmd.is_none() || config::has_extra_fields(entry);
        (cmd, incomplete)
    }
    #[cfg(not(windows))]
    {
        let cmd = cli_cmd_head(cli, "claude").map(|head| {
            format!(
                "{head} mcp add-json --scope user kura {}",
                shell_single_quote(&safe.to_string())
            )
        });
        let incomplete = redacted || cmd.is_none();
        (cmd, incomplete)
    }
}

/// 기존 kura 등록을 지우고 `json`으로 다시 만든다. 실패하면 `old` 스냅숏으로 원복한다.
/// remove는 스냅숏 유무와 무관하게 돌린다(CLI만 항목을 보는 환경에서 add가 «already exists»로 죽지 않게).
/// 부르는 쪽이 `REREGISTER`를 쥐고 스냅숏을 읽은 뒤 부른다.
fn reregister(cli: &Path, json: &str, old: Option<Value>) -> Result<(), ConnectError> {
    let _ = run(cli, &["mcp", "remove", "--scope", "user", "kura"], None);
    let failure = match run(
        cli,
        &["mcp", "add-json", "--scope", "user", "kura"],
        Some(json),
    ) {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => tf!(
            "등록하지 못했습니다: {}",
            "Registration failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => tf!("claude를 실행하지 못했습니다: {e}", "Couldn't run claude: {e}"),
    };
    let Some(old) = old else {
        return Err(bare(failure));
    };
    let old_json = old.to_string();
    let restored = run(
        cli,
        &["mcp", "add-json", "--scope", "user", "kura"],
        Some(&old_json),
    )
    .is_ok_and(|o| o.status.success());
    let (command, redacted) = restore_command(cli, &old);
    let backup_dir = if (redacted || command.is_none()) && !restored {
        crate::store::data_dir()
            .and_then(|d| {
                crate::store::write_atomic(&d.join("claude_mcp_backup.json"), old_json.as_bytes())
                    .map(|()| crate::policy::data_dir_label(&d))
            })
            .ok()
    } else {
        None
    };
    let note = if restored {
        ts!(
            " 기존 등록은 그대로 되돌려 놓았습니다.",
            " Your previous entry was put back."
        )
        .to_string()
    } else if let Some(dir_label) = backup_dir {
        if command.is_some() {
            tf!(
                " 기존 kura 등록을 되돌리지 못했습니다 — 비밀 값은 가렸고 원본은 {dir_label}/claude_mcp_backup.json 에 저장했습니다.",
                " Couldn't restore your previous kura entry — secrets are hidden below and the original was saved to {dir_label}/claude_mcp_backup.json."
            )
        } else {
            tf!(
                " 기존 kura 등록을 되돌리지 못했습니다 — 원본을 {dir_label}/claude_mcp_backup.json 에 저장했습니다.",
                " Couldn't restore your previous kura entry — the original was saved to {dir_label}/claude_mcp_backup.json."
            )
        }
    } else if redacted || command.is_none() {
        ts!(
            " 기존 kura 등록을 되돌리지 못했습니다 — 안전한 복구 명령을 만들지 못했고 원본 백업도 저장하지 못했습니다.",
            " Couldn't restore your previous kura entry — no safe restore command could be built and the backup couldn't be saved."
        )
        .to_string()
    } else {
        ts!(
            " 기존 kura 등록을 되돌리지 못했습니다 — 아래 명령으로 직접 등록하십시오.",
            " Couldn't restore your previous kura entry — register it yourself with the command below."
        )
        .to_string()
    };
    // 자동 원복 성공 여부와 무관하게 수동 재시도 중 유실에 대비해 복구 명령을 준다.
    Err(ConnectError {
        message: format!("{failure}{note}"),
        restore_command: command,
    })
}

fn register(password: Option<String>) -> Result<(), ConnectError> {
    let Some(cli) = find_claude_cli() else {
        return Err(bare(missing_cli_message("claude")));
    };
    let mcp = require_mcp()?;
    let _one = try_guard(&REREGISTER)?;
    // 깨진 설정이면 키를 만들기 전에 멈춘다.
    let old = read_claude_entry_strict().map_err(bare)?;
    crate::agents::ensure_key(ID, password).map_err(bare)?;
    let json = entry_json(&mcp, old.as_ref());
    reregister(&cli, &json, old)
}

fn heal(ours: &Path) -> Option<String> {
    let _one = REREGISTER.lock().unwrap_or_else(|e| e.into_inner());
    let entry = read_claude_entry_strict().ok()??;
    let old = entry.get("command")?.as_str()?.to_string();
    if !should_heal(&old, ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    let cli = find_claude_cli()?;
    let mut next = entry.clone();
    next["command"] = Value::String(ours.to_string_lossy().into_owned());
    Some(match reregister(&cli, &next.to_string(), Some(entry)) {
        Ok(()) => format!(
            "Claude Code 등록을 이 앱으로 고쳤습니다: {old} → {}",
            ours.display()
        ),
        Err(e) => format!(
            "Claude Code 등록 고치기 실패(옛 등록 유지 시도): {}",
            e.message
        ),
    })
}

pub(super) struct ClaudeCode;

impl AiClient for ClaudeCode {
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
