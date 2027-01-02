// 외부 CLI 실행 — PATH 보강, 시간 제한 실행(프로세스 그룹째 종료), 앱 내장 CLI 판별과 복구 명령 머리.

use super::quote::shell_quote;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Claude 데스크톱 앱이 내려받아 두는 Claude Code 폴더(홈 기준).
pub(super) const CLAUDE_DESKTOP_CODE_DIR: &str = "Library/Application Support/Claude/claude-code";

/// ChatGPT 데스크톱 앱에 든 Codex CLI(앱 묶음 기준 상대 경로).
pub(super) const CHATGPT_BUNDLED_CODEX: &str =
    "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";

pub(super) fn is_chatgpt_bundled(p: &Path) -> bool {
    p.ends_with(CHATGPT_BUNDLED_CODEX)
}

/// 데스크톱 앱 안에 든 CLI인지 판정한다(터미널 PATH에 없으니 복구 명령에 절대 경로를 써야 한다).
pub(super) fn is_app_bundled_cli(p: &Path) -> bool {
    is_chatgpt_bundled(p)
        || p.to_string_lossy()
            .contains(&format!("/{CLAUDE_DESKTOP_CODE_DIR}/"))
}

/// 사용자에게 보여 줄 명령의 머리 — 앱 내장본만 절대 경로, 나머지는 이름.
pub(super) fn cli_cmd_head(cli: &Path, name: &str) -> Option<String> {
    if is_app_bundled_cli(cli) {
        shell_quote(&cli.to_string_lossy())
    } else {
        Some(name.into())
    }
}

/// 보강 PATH 목록 — CLI가 든 폴더(nvm·Homebrew는 node가 같은 폴더에 있다)를 앞에 붙인다.
pub(super) fn augmented_path(cli: &Path, rest: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = cli.parent().map(Path::to_path_buf).into_iter().collect();
    #[cfg(unix)]
    {
        paths.push(PathBuf::from("/opt/homebrew/bin"));
        paths.push(PathBuf::from("/usr/local/bin"));
    }
    if let Some(rest) = rest {
        paths.extend(std::env::split_paths(&rest).filter(|d| d.is_absolute()));
    }
    // Kura를 켠 뒤 설치한 Node.js는 이미 받은 PATH에 없으므로 기본 설치 위치를 덧붙인다.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
        paths.push(root.join("nodejs"));
    }
    paths
}

/// 외부 CLI 실행용 `Command`를 조립한다. node 스크립트 CLI는 GUI 앱의 좁은 PATH로는 뜨지 않아 보강한다.
pub(super) fn build_cli_command(cli: &Path, augment_path: bool) -> Command {
    let mut cmd = Command::new(cli);
    if augment_path {
        if let Ok(joined) = std::env::join_paths(augmented_path(cli, std::env::var_os("PATH"))) {
            cmd.env("PATH", joined);
        }
    }
    cmd
}

/// 자식 프로세스를 최대 `secs`초 기다린다. 넘기면 프로세스 그룹째 종료하고 TimedOut을 돌려준다.
#[cfg(unix)]
pub(super) fn output_within(mut cmd: Command, secs: u64) -> std::io::Result<std::process::Output> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    // 셸이 띄운 손자까지 한꺼번에 끝낼 수 있도록 새 프로세스 그룹의 우두머리로 띄운다.
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let pid = child.id();
    // 손자가 파이프를 물고 있어도 여기서 막히지 않도록 기다리기는 다른 스레드에서 한다.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(out) => out,
        Err(_) => {
            let group = format!("-{pid}");
            let _ = Command::new("/bin/kill")
                .args(["-TERM", "--", &group])
                .status();
            // SIGTERM에 즉시 종료되면 고정 1.5초 대기 없이 바로 회수한다.
            if rx
                .recv_timeout(std::time::Duration::from_millis(1500))
                .is_err()
            {
                let _ = Command::new("/bin/kill")
                    .args(["-9", "--", &group])
                    .status();
            }
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ))
        }
    }
}

/// 자식 프로세스를 최대 `secs`초 기다린다(Windows). 콘솔 창을 띄우지 않고, 초과 시 프로세스 트리 전체를 종료한다.
#[cfg(windows)]
pub(super) fn output_within(mut cmd: Command, secs: u64) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(out) => out,
        Err(_) => {
            let taskkill = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("System32")
                .join("taskkill.exe");
            let _ = Command::new(taskkill)
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ))
        }
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn output_within(mut cmd: Command, _secs: u64) -> std::io::Result<std::process::Output> {
    cmd.stdin(std::process::Stdio::null()).output()
}
