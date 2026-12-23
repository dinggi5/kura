// 외부 CLI 실행 — PATH 보강, 시간 제한 실행(프로세스 그룹째 종료), 앱 내장 CLI 판별과 복구 명령 머리.

use super::common::shell_single_quote;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MDFIND_TIMEOUT_SECS: u64 = 2;
const MDFIND_CACHE_TTL: Duration = Duration::from_secs(30);

/// `/usr/bin/mdfind`로 번들 ID를 최대 2초 안에 조회하고 결과를 30초 캐시한다(`fresh`면 캐시 우회).
pub(super) fn mdfind_bundle_cached(
    cache: &Mutex<Option<(Instant, bool)>>,
    bundle_id: &str,
    fresh: bool,
) -> bool {
    if !fresh {
        if let Some((at, found)) = *cache.lock().unwrap_or_else(|e| e.into_inner()) {
            if at.elapsed() < MDFIND_CACHE_TTL {
                return found;
            }
        }
    }
    let mut cmd = Command::new("/usr/bin/mdfind");
    cmd.arg(format!("kMDItemCFBundleIdentifier == '{bundle_id}'"));
    let found = output_within(cmd, MDFIND_TIMEOUT_SECS)
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty());
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), found));
    found
}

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
pub(super) fn cli_cmd_head(cli: &Path, name: &str) -> String {
    if is_app_bundled_cli(cli) {
        shell_single_quote(&cli.to_string_lossy())
    } else {
        name.into()
    }
}

/// 보강 PATH 목록 — CLI가 든 폴더(nvm·Homebrew는 node가 같은 폴더에 있다)를 앞에 붙인다.
pub(super) fn augmented_path(cli: &Path, rest: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = cli.parent().map(Path::to_path_buf).into_iter().collect();
    paths.push(PathBuf::from("/opt/homebrew/bin"));
    paths.push(PathBuf::from("/usr/local/bin"));
    if let Some(rest) = rest {
        paths.extend(std::env::split_paths(&rest).filter(|d| d.is_absolute()));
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
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let _ = Command::new("/bin/kill")
                .args(["-9", "--", &group])
                .status();
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ))
        }
    }
}
