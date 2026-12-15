// Claude Code 사용자 범위 MCP 멱등 재등록, 실패 시 복원 명령 생성 및 시작 시 경로 자가 복구.

use super::detect::{find_claude_cli, path_is_temp_location, registered_cli_entry};
use super::ConnectError;
use crate::i18n::{tf, ts};
use std::process::Command;

/// 셸 인자용 작은따옴표 이스케이프(내부 `'`를 `'\''`로 치환).
pub(super) fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `reregister`가 새 등록을 작성하는 방식.
pub(super) enum AddWith<'a> {
    /// `claude mcp add --scope user kura -- <경로>`.
    Path(&'a std::path::Path),
    /// `claude mcp add-json --scope user kura <json>`(기존 args·env를 유지한 채 command만 갱신).
    Json(String),
}

/// 기존 `kura` 등록을 제거하고 새로 등록한다(멱등 재등록).
/// 제거 전 기존 항목을 스냅숏해 두고, 새 등록이 실패하면 `add-json`으로 복원을 시도한다.
pub(super) fn reregister(cli: &std::path::Path, add: AddWith) -> Result<(), ConnectError> {
    let old_entry = registered_cli_entry();
    let _ = Command::new(cli)
        .args(["mcp", "remove", "--scope", "user", "kura"])
        .output();
    let mut cmd = Command::new(cli);
    match &add {
        AddWith::Path(mcp) => cmd
            .args(["mcp", "add", "--scope", "user", "kura", "--"])
            .arg(mcp),
        AddWith::Json(json) => cmd
            .args(["mcp", "add-json", "--scope", "user", "kura"])
            .arg(json),
    };
    let failure = match cmd.output() {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => tf!(
            "등록 실패: {}",
            "Registration failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => tf!("claude 실행 실패: {e}", "Couldn't run claude: {e}"),
    };
    let (restore_note, restore_command) = match old_entry {
        Some(old) => {
            let old_json = old.to_string();
            let restored = Command::new(cli)
                .args(["mcp", "add-json", "--scope", "user", "kura"])
                .arg(&old_json)
                .output()
                .is_ok_and(|o| o.status.success());
            let note = if restored {
                ts!(
                    " 기존 등록은 그대로 되돌려 놨어요.",
                    " Your previous entry was put back."
                )
            } else {
                ts!(" 기존 kura 등록을 복원하지 못했어요 — 아래 명령으로 직접 등록하세요.", " Couldn't restore your previous kura entry — register it yourself with the command below.")
            };
            // 자동 복원 성공 여부와 무관하게 수동 재시도 중 유실 시 되돌릴 수 있도록 복원 명령을 포함한다.
            (
                note,
                Some(format!(
                    "claude mcp add-json --scope user kura {}",
                    shell_single_quote(&old_json)
                )),
            )
        }
        None => ("", None),
    };
    Err(ConnectError {
        message: format!("{failure}{restore_note}"),
        restore_command,
    })
}

/// 실행 파일이 `.app/Contents/MacOS/` 번들 내부인지 확인한다.
pub(super) fn is_app_bundle_exe(exe: &std::path::Path) -> bool {
    let Some(macos) = exe.parent() else { return false };
    let Some(contents) = macos.parent() else { return false };
    let Some(app) = contents.parent() else { return false };
    macos.file_name().is_some_and(|n| n == "MacOS")
        && contents.file_name().is_some_and(|n| n == "Contents")
        && app.extension().is_some_and(|e| e == "app")
}

/// 기존 Claude Code 등록을 현재 설치본으로 자가 복구할지 판정한다.
/// 파일명이 `kura-mcp`이면서 존재하지 않거나, 임시 위치이거나, 다른 `.app` 번들을 가리킬 때만 복구한다
/// (살아 있는 번들 외 개발 경로·래퍼 스크립트는 건드리지 않는다).
pub(super) fn should_heal(
    old: &str,
    ours: &std::path::Path,
    exists: impl Fn(&std::path::Path) -> bool,
    is_temp: impl Fn(&std::path::Path) -> bool,
) -> bool {
    let old = std::path::Path::new(old);
    if old == ours || old.file_name().is_none_or(|n| n != "kura-mcp") {
        return false;
    }
    !exists(old) || is_temp(old) || is_app_bundle_exe(old)
}

/// 시작 시 백그라운드에서 기존 Claude Code 등록 경로가 어긋났으면 현재 번들로 복구한다.
/// 정식 앱 번들에서만 실행하며, 기존 `kura` 등록이 없으면 동의 없이 새 등록을 만들지 않는다.
pub(crate) fn spawn_heal() {
    std::thread::spawn(|| {
        if let Some(msg) = heal_cli_registration() {
            eprintln!("[kura] {msg}");
        }
    });
}

fn heal_cli_registration() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    if !is_app_bundle_exe(&exe) || path_is_temp_location(&exe) {
        return None;
    }
    let ours = exe.parent()?.join("kura-mcp");
    if !ours.is_file() {
        return None;
    }
    let entry = registered_cli_entry()?;
    let old = entry.get("command")?.as_str()?.to_string();
    if !should_heal(&old, &ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    let cli = find_claude_cli()?;
    let mut next = entry.clone();
    next["command"] = serde_json::Value::String(ours.to_string_lossy().into_owned());
    Some(match reregister(&cli, AddWith::Json(next.to_string())) {
        Ok(()) => format!("Claude Code 등록을 이 앱으로 고쳤어요: {old} → {}", ours.display()),
        Err(e) => format!("Claude Code 등록 고치기 실패(옛 등록 유지 시도): {}", e.message),
    })
}
