// Windows 전용 AI 연결 단위 테스트 — 실행 파일 신뢰 검증·후보 탐색·보강 PATH.

use super::claude_code::claude_candidates;
use super::codex::codex_candidates;
use super::common::is_mcp_bin_name;
use super::fsutil::is_trusted_executable;
use super::process::{augmented_path, build_cli_command, output_within};
use super::windows::UserDirs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let r: u64 = rand::random();
        let p = std::env::temp_dir().join(format!("kura-connect-win-{tag}-{r:016x}"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn trusted_executable_rules_windows() {
    let dir = TempDir::new("trust");
    let exe = dir.0.join("claude.exe");
    let cmd = dir.0.join("codex.CMD");
    let txt = dir.0.join("claude.txt");
    let no_ext = dir.0.join("claude");
    std::fs::write(&exe, b"MZ").unwrap();
    std::fs::write(&cmd, b"@echo off\r\n").unwrap();
    std::fs::write(&txt, b"nope").unwrap();
    std::fs::write(&no_ext, b"nope").unwrap();

    assert!(is_trusted_executable(&exe));
    assert!(is_trusted_executable(&cmd));
    assert!(!is_trusted_executable(&txt));
    assert!(!is_trusted_executable(&no_ext));
    assert!(!is_trusted_executable(Path::new("claude.exe")));
    assert!(!is_trusted_executable(&dir.0));
    assert!(!is_trusted_executable(&dir.0.join("none.exe")));
    assert!(!is_trusted_executable(Path::new(r"\\server\share\claude.exe")));
}

// Everyone 쓰기 권한이 열린 파일이나 부모 디렉터리 안의 실행 파일은 DACL 검증에서 차단한다.
#[test]
fn world_writable_file_and_parent_are_rejected_windows() {
    let dir = TempDir::new("dacl");
    let bad_file = dir.0.join("open.exe");
    std::fs::write(&bad_file, b"MZ").unwrap();
    assert!(is_trusted_executable(&bad_file));
    let grant = std::process::Command::new("icacls")
        .arg(&bad_file)
        .args(["/grant", "*S-1-1-0:(W)"])
        .status()
        .unwrap();
    assert!(grant.success());
    assert!(!is_trusted_executable(&bad_file));

    let open_dir = dir.0.join("open-dir");
    std::fs::create_dir_all(&open_dir).unwrap();
    let nested = open_dir.join("claude.exe");
    std::fs::write(&nested, b"MZ").unwrap();
    assert!(is_trusted_executable(&nested));
    let grant_dir = std::process::Command::new("icacls")
        .arg(&open_dir)
        .args(["/grant", "*S-1-1-0:(W)"])
        .status()
        .unwrap();
    assert!(grant_dir.success());
    assert!(!is_trusted_executable(&nested));
}

fn user_dirs(home: &Path) -> UserDirs {
    UserDirs {
        home: Some(home.into()),
        roaming: Some(home.join(r"AppData\Roaming")),
        local: Some(home.join(r"AppData\Local")),
    }
}

#[test]
fn claude_candidate_order_windows() {
    let home = TempDir::new("claude-home");
    let custom = home.0.join("custom-bin");
    let path = std::env::join_paths([custom.as_path(), Path::new(r"rel\bin")]).unwrap();
    let c = claude_candidates(&user_dirs(&home.0), Some(path));
    assert_eq!(
        c,
        [
            home.0.join(r".local\bin\claude.exe"),
            home.0.join(r".claude\local\claude.exe"),
            home.0.join(r"AppData\Local\Programs\claude\claude.exe"),
            home.0.join(r"AppData\Roaming\npm\claude.cmd"),
            home.0.join(r"AppData\Local\Microsoft\WinGet\Links\claude.exe"),
            custom.join("claude.exe"),
            custom.join("claude.cmd"),
        ]
    );
}

#[test]
fn codex_candidate_order_windows() {
    let home = TempDir::new("codex-home");
    let custom = home.0.join("p-bin");
    let path = std::env::join_paths([custom.as_path(), Path::new(r".\rel")]).unwrap();
    let c = codex_candidates(&user_dirs(&home.0), Some(path));
    assert_eq!(
        c,
        [
            home.0.join(r".local\bin\codex.exe"),
            home.0.join(r"AppData\Local\Programs\OpenAI\Codex\bin\codex.exe"),
            home.0.join(r"AppData\Roaming\npm\codex.cmd"),
            home.0.join(r"AppData\Local\Microsoft\WinGet\Links\codex.exe"),
            custom.join("codex.exe"),
            custom.join("codex.cmd"),
        ]
    );
}

// 옮겨진 로밍 폴더를 따라가고, 데스크톱 앱 별칭·PATH의 원격 UNC 경로는 CLI 후보에서 뺀다.
#[test]
fn redirected_roaming_and_store_alias_windows() {
    let dirs = UserDirs {
        roaming: Some(PathBuf::from(r"\\corp\profiles\a\Roaming")),
        ..Default::default()
    };
    let path = std::env::join_paths([
        r"C:\Users\a\AppData\Local\Microsoft\WindowsApps",
        r"C:\Users\a\AppData\Local\microsoft\windowsapps\",
        r"\\evil\share\bin",
        r"C:\tools",
    ])
    .unwrap();
    assert_eq!(
        claude_candidates(&dirs, Some(path)),
        [
            PathBuf::from(r"\\corp\profiles\a\Roaming\npm\claude.cmd"),
            PathBuf::from(r"C:\tools\claude.exe"),
            PathBuf::from(r"C:\tools\claude.cmd"),
        ]
    );
}

#[test]
fn augmented_path_puts_cli_dir_first_windows() {
    let rest = std::env::join_paths([r"C:\Windows\System32", "rel"]).unwrap();
    let p = augmented_path(Path::new(r"C:\Users\a\npm\codex.cmd"), Some(rest));
    assert_eq!(p[0], PathBuf::from(r"C:\Users\a\npm"));
    assert_eq!(p[1], PathBuf::from(r"C:\Windows\System32"));
    assert!(p.last().unwrap().ends_with("nodejs"));
    assert!(!p.iter().any(|d| d == Path::new("rel")));
}

// npm이 만드는 `.cmd` 실행기에도 공백·따옴표가 든 인자가 그대로 닿는다.
#[test]
fn cmd_shim_receives_json_argument_windows() {
    let dir = TempDir::new("shim dir");
    let shim = dir.0.join("claude.cmd");
    std::fs::write(&shim, "@echo off\r\necho %*\r\n").unwrap();
    let mut cmd = build_cli_command(&shim, true);
    cmd.arg(r#"{"command":"C:\\Program Files\\Kura\\kura-mcp.exe"}"#);
    let out = output_within(cmd, 10).unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#""{""command"":""C:\\Program Files\\Kura\\kura-mcp.exe""}""#
    );
}

#[test]
fn mcp_bin_name_detection_windows() {
    assert!(is_mcp_bin_name(Path::new(r"C:\Program Files\Kura\kura-mcp.exe")));
    assert!(is_mcp_bin_name(Path::new(r"C:\Kura\KURA-MCP.EXE")));
    assert!(!is_mcp_bin_name(Path::new(r"C:\Kura\kura-mcp.bat")));
    assert!(!is_mcp_bin_name(Path::new(r"C:\Kura\kura-mcp")));
    assert!(!is_mcp_bin_name(Path::new("")));
}

#[test]
fn output_within_times_out_windows() {
    let mut echo = std::process::Command::new("cmd");
    echo.args(["/C", "echo", "hi"]);
    let ok = output_within(echo, 5).unwrap();
    assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "hi");
    let mut slow = std::process::Command::new("ping");
    slow.args(["-n", "31", "127.0.0.1"]);
    let started = std::time::Instant::now();
    let err = output_within(slow, 1).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    assert!(started.elapsed() < std::time::Duration::from_millis(3500));
}
