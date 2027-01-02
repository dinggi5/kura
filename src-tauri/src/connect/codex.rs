// Codex — codex CLI·설정 폴더(CODEX_HOME) 탐색, `config.toml` 판독, CLI 등록 대행과 자가 복구.
// codex CLI는 node 스크립트라 GUI 앱의 PATH로는 뜨지 않아 CLI 폴더를 PATH 앞에 붙여 실행한다.

mod config;

#[cfg(test)]
pub(super) use config::parse_codex_entry;
pub(super) use config::{codex_entry_lenient, CodexEntry};

#[cfg(not(windows))]
use super::common::dirs_by_version_desc;
use super::common::{
    bare, env_is_public, missing_cli_message, path_is_temp_location, require_mcp,
    should_heal, try_guard,
};
use super::fsutil::{is_trusted_executable, read_to_string_limited};
#[cfg(not(windows))]
use super::process::CHATGPT_BUNDLED_CODEX;
use super::process::{build_cli_command, cli_cmd_head, is_chatgpt_bundled, output_within};
use super::quote::shell_quote;
#[cfg(windows)]
use super::windows::{cli_candidates, UserDirs};
use super::{AiClient, ConnectError};
use crate::i18n::{tf, ts};
use config::{parse_codex_entry as parse_entry, CODEX_TOML_MAX_BYTES};
use kura_shared::agent::AGENT_ENV;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const ID: &str = "codex";
const CLI_TIMEOUT_SECS: u64 = 30;
#[cfg(unix)]
const SHELL_TIMEOUT_SECS: u64 = 5;
#[cfg(any(unix, test))]
const SHELL_MARK: &str = "__KURA_CODEX_HOME__";

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 로그인 셸의 CODEX_HOME. Finder로 띄운 앱은 `.zshrc`의 export를 못 보므로 한 번만 읽어 둔다.
static SHELL_CODEX_HOME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// 셸 출력에서 표지 사이 값을 꺼낸다(`-i` 셸은 rc 파일이 찍는 글자가 섞일 수 있다).
#[cfg(any(unix, test))]
pub(super) fn parse_shell_codex_home(out: &str) -> Option<String> {
    let start = out.find(SHELL_MARK)? + SHELL_MARK.len();
    let end = start + out[start..].find(SHELL_MARK)?;
    let v = out[start..end].trim();
    (!v.is_empty()).then(|| v.to_string())
}

#[cfg(unix)]
fn probe_shell_codex_home() -> Option<String> {
    // 앱 자신의 환경에 있으면 그게 답이다(터미널에서 띄운 경우).
    if std::env::var("CODEX_HOME").is_ok_and(|v| !v.trim().is_empty()) {
        return None;
    }
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| is_trusted_executable(Path::new(s)))
        .unwrap_or_else(|| "/bin/zsh".into());
    let mut cmd = Command::new(shell);
    cmd.args([
        "-ilc",
        &format!("printf '{SHELL_MARK}%s{SHELL_MARK}' \"${{CODEX_HOME-}}\""),
    ]);
    let out = output_within(cmd, SHELL_TIMEOUT_SECS).ok()?;
    parse_shell_codex_home(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(unix))]
fn probe_shell_codex_home() -> Option<String> {
    None
}

fn shell_codex_home_blocking() -> Option<String> {
    SHELL_CODEX_HOME.get_or_init(probe_shell_codex_home).clone()
}

/// 앱 시작 시 로그인 셸의 CODEX_HOME을 미리 읽는다.
/// ChatGPT 앱 내장본만 있으면 읽지 않는다 — 그 Codex는 셸 환경을 못 보므로 앱 환경 → `~/.codex`를 쓴다.
pub(super) fn probe_codex_home() {
    if find_codex_cli().is_some_and(|p| !is_chatgpt_bundled(&p)) {
        let _ = shell_codex_home_blocking();
    }
}

/// codex가 읽는 설정 폴더 — 앱 환경 CODEX_HOME → 로그인 셸 CODEX_HOME(읽혀 있을 때만) → `~/.codex`.
pub(super) fn codex_home() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = super::common::test_home::get() {
        return Some(dir.join(".codex"));
    }
    if let Ok(dir) = std::env::var("CODEX_HOME") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    if let Some(Some(dir)) = SHELL_CODEX_HOME.get() {
        return Some(PathBuf::from(dir));
    }
    super::common::home_dir().map(|h| h.join(".codex"))
}

pub(super) fn find_codex_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates = codex_candidates(&UserDirs::current(), std::env::var_os("PATH"));
    #[cfg(not(windows))]
    let candidates = codex_candidates(dirs::home_dir().as_deref(), std::env::var_os("PATH"));
    candidates
        .into_iter()
        .find(|p| is_trusted_executable(p))
}

/// 찾는 순서: 사용자가 따로 설치한 CLI(`~/.local/bin` · nvm 최신 버전 · Homebrew · PATH)가 먼저, ChatGPT 앱 내장본은 맨 끝.
#[cfg(not(windows))]
pub(super) fn codex_candidates(
    home: Option<&Path>,
    path: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        out.push(home.join(".local/bin/codex"));
        out.extend(
            dirs_by_version_desc(&home.join(".nvm/versions/node"))
                .into_iter()
                .map(|v| v.join("bin/codex")),
        );
    }
    out.push(PathBuf::from("/opt/homebrew/bin/codex"));
    out.push(PathBuf::from("/usr/local/bin/codex"));
    if let Some(path) = path {
        out.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join("codex")),
        );
    }
    out.push(PathBuf::from("/Applications").join(CHATGPT_BUNDLED_CODEX));
    if let Some(home) = home {
        out.push(home.join("Applications").join(CHATGPT_BUNDLED_CODEX));
    }
    out
}

/// Windows Codex CLI 후보 — 사용자 로컬과 공식 설치 스크립트(`%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`)를 먼저 본다.
#[cfg(windows)]
pub(super) fn codex_candidates(
    dirs: &UserDirs,
    path: Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let native = [
        dirs.home.as_ref().map(|h| h.join(r".local\bin")),
        dirs.local
            .as_ref()
            .map(|l| l.join(r"Programs\OpenAI\Codex\bin")),
    ];
    cli_candidates("codex", dirs, &native, path)
}

fn read_config_text() -> Result<Option<String>, std::io::Error> {
    let Some(cfg) = codex_home().map(|h| h.join("config.toml")) else {
        return Ok(None);
    };
    match read_to_string_limited(&cfg, CODEX_TOML_MAX_BYTES) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 상태 표시용 현재 kura 항목(읽기 실패·손상은 없음으로 본다).
pub(super) fn registered_entry() -> Option<CodexEntry> {
    read_config_text()
        .ok()
        .flatten()
        .and_then(|t| codex_entry_lenient(&t))
}

fn codex_command(cli: &Path) -> Command {
    let mut cmd = build_cli_command(cli, true);
    // 앱이 읽는 것과 같은 설정 폴더에 쓰도록 로그인 셸에서만 잡힌 CODEX_HOME을 넘긴다(내장본 제외).
    if let Some(dir) = SHELL_CODEX_HOME
        .get()
        .cloned()
        .flatten()
        .filter(|_| !is_chatgpt_bundled(cli))
    {
        cmd.env("CODEX_HOME", dir);
    }
    cmd
}

/// `codex mcp add` 인자(`--env` 목록과 `-- <command>`). `keyed`면 `KURA_AGENT=codex`를 맨 앞에 넣는다.
pub(super) fn add_args(
    keyed: bool,
    env: &[(String, String)],
    command: &Path,
) -> Vec<std::ffi::OsString> {
    let mut out: Vec<std::ffi::OsString> = vec!["mcp".into(), "add".into(), "kura".into()];
    if keyed {
        out.push("--env".into());
        out.push(format!("{AGENT_ENV}={ID}").into());
    }
    for (k, v) in env {
        out.push("--env".into());
        out.push(format!("{k}={v}").into());
    }
    out.push("--".into());
    out.push(command.as_os_str().to_owned());
    out
}

/// 사람이 칠 복구 명령 — 공개 설정 외 env 값은 가린다. 안전하게 인용할 수 없으면 None.
pub(super) fn restore_command(
    head: &str,
    keyed: bool,
    env: &[(String, String)],
    command: &str,
) -> Option<String> {
    let mut flags = String::new();
    if keyed {
        flags.push_str(&format!(" --env {AGENT_ENV}={ID}"));
    }
    for (k, v) in env {
        let shown = if env_is_public(k) {
            format!("{k}={v}")
        } else {
            format!("{k}=<VALUE>")
        };
        let quoted = shell_quote(&shown)?;
        flags.push_str(&format!(" --env {quoted}"));
    }
    let quoted_cmd = shell_quote(command)?;
    Some(format!("{head} mcp add kura{flags} -- {quoted_cmd}"))
}

fn run_add(
    cli: &Path,
    keyed: bool,
    env: &[(String, String)],
    command: &Path,
) -> std::io::Result<std::process::Output> {
    let mut c = codex_command(cli);
    c.args(add_args(keyed, env, command));
    output_within(c, CLI_TIMEOUT_SECS)
}

/// 기존 kura를 지우고 다시 등록한다. 실패하면 옛 항목(command·env)으로 원복하고 값 가린 복구 명령을 준다.
fn reregister(
    cli: &Path,
    keyed: bool,
    env: &[(String, String)],
    mcp: &Path,
    old: Option<&CodexEntry>,
) -> Result<(), ConnectError> {
    let mut rm = codex_command(cli);
    rm.args(["mcp", "remove", "kura"]);
    let _ = output_within(rm, CLI_TIMEOUT_SECS);
    let failure = match run_add(cli, keyed, env, mcp) {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => tf!(
            "등록하지 못했습니다: {}",
            "Registration failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => tf!("codex를 실행하지 못했습니다: {e}", "Couldn't run codex: {e}"),
    };
    let restore_command = old.and_then(|o| {
        let cmd = o.command.as_deref()?;
        let _ = run_add(cli, o.keyed, &o.extra_env, Path::new(cmd));
        let head = cli_cmd_head(cli, "codex")?;
        restore_command(&head, o.keyed, &o.extra_env, cmd)
    });
    Err(ConnectError {
        message: failure,
        restore_command,
    })
}

fn register(password: Option<String>) -> Result<(), ConnectError> {
    let Some(cli) = find_codex_cli() else {
        return Err(bare(missing_cli_message("codex")));
    };
    // 등록 전에 설정 폴더를 확정한다(블로킹 스레드라 기다려도 된다). 내장본은 상태 조회와 같은 규칙을 따른다.
    if !is_chatgpt_bundled(&cli) {
        let _ = shell_codex_home_blocking();
    }
    let mcp = require_mcp()?;
    let _one = try_guard(&LOCK)?;
    let text = read_config_text().map_err(|e| {
        bare(tf!(
            "Codex 설정(config.toml)을 읽지 못해 등록을 멈췄습니다: {e}",
            "Couldn't read Codex config.toml, so registration was stopped: {e}"
        ))
    })?;
    let old = match text.as_deref().map(parse_entry).transpose() {
        Ok(o) => o.flatten(),
        Err(e) => {
            return Err(bare(tf!(
                "Codex 설정(config.toml) 형식이 손상돼 등록을 멈췄습니다: {e}",
                "Codex config.toml is malformed, so registration was stopped: {e}"
            )))
        }
    };
    if old.as_ref().is_some_and(|o| o.command.is_none()) {
        return Err(bare(
            ts!(
                "기존 Codex kura 설정을 해석하지 못해 안전을 위해 등록을 멈췄습니다. config.toml 의 [mcp_servers.kura] 를 확인해 주십시오.",
                "Couldn't read the existing Codex kura entry, so registration was stopped to avoid data loss. Check [mcp_servers.kura] in config.toml."
            )
            .into(),
        ));
    }
    let env = old
        .as_ref()
        .map(|o| o.extra_env.clone())
        .unwrap_or_default();
    // 키 발급이 실패하면 설정은 건드리지 않는다.
    crate::agents::ensure_key(ID, password).map_err(bare)?;
    reregister(&cli, true, &env, &mcp, old.as_ref())
}

fn heal(ours: &Path) -> Option<String> {
    let cli = find_codex_cli()?;
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = parse_entry(&read_config_text().ok()??).ok()??;
    let cmd = old.command.clone()?;
    // CLI 재등록으로 옮길 수 없는 칸이 있으면 사람이 고르게 둔다.
    if old.lossy || !should_heal(&cmd, ours, |p| p.exists(), path_is_temp_location) {
        return None;
    }
    Some(
        match reregister(&cli, old.keyed, &old.extra_env, ours, Some(&old)) {
            Ok(()) => format!(
                "Codex 등록을 이 앱으로 고쳤습니다: {cmd} → {}",
                ours.display()
            ),
            Err(e) => format!("Codex 등록 고치기 실패(옛 등록 유지 시도): {}", e.message),
        },
    )
}

pub(super) struct Codex;

impl AiClient for Codex {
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
