// Windows 전용 AI 연결 단위 테스트 — 실행 파일 신뢰 검증·후보 탐색·보강 PATH.

use super::claude_code::claude_candidates;
use super::codex::codex_candidates;
use super::common::is_mcp_bin_name;
use super::fsutil::is_trusted_executable;
use super::process::{augmented_path, output_within};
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
}

#[test]
fn claude_candidate_order_windows() {
    let home = TempDir::new("claude-home");
    let custom = home.0.join("custom-bin");
    let path = std::env::join_paths([custom.as_path(), Path::new(r"rel\bin")]).unwrap();
    let c = claude_candidates(Some(&home.0), Some(path));
    assert_eq!(c[0], home.0.join(r".local\bin\claude.exe"));
    assert_eq!(c[1], home.0.join(r".claude\local\claude.exe"));
    assert_eq!(c[2], home.0.join(r"AppData\Roaming\npm\claude.cmd"));
    assert_eq!(c[3], home.0.join(r"AppData\Local\Programs\claude\claude.exe"));
    assert_eq!(c[4], custom.join("claude.exe"));
    assert_eq!(c[5], custom.join("claude.cmd"));
    assert_eq!(c.len(), 6);
}

#[test]
fn codex_candidate_order_windows() {
    let home = TempDir::new("codex-home");
    let custom = home.0.join("p-bin");
    let path = std::env::join_paths([custom.as_path(), Path::new(r".\rel")]).unwrap();
    let c = codex_candidates(Some(&home.0), Some(path));
    assert_eq!(c[0], home.0.join(r".local\bin\codex.exe"));
    assert_eq!(c[1], home.0.join(r"AppData\Roaming\npm\codex.cmd"));
    assert_eq!(c[2], custom.join("codex.exe"));
    assert_eq!(c[3], custom.join("codex.cmd"));
    assert_eq!(c.len(), 4);
}

#[test]
fn augmented_path_puts_cli_dir_first_windows() {
    let rest = std::env::join_paths([r"C:\Windows\System32", "rel"]).unwrap();
    let p = augmented_path(Path::new(r"C:\Users\a\npm\codex.cmd"), Some(rest));
    assert_eq!(p[0], PathBuf::from(r"C:\Users\a\npm"));
    assert_eq!(p[1], PathBuf::from(r"C:\Windows\System32"));
    assert!(!p.iter().any(|d| d == Path::new("rel")));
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
