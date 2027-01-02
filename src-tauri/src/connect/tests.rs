// AI 연결 로컬 감지·임시 위치 판정·자가 복구 판정 단위 테스트.

use super::claude_code::{claude_json_kura_command, claude_json_kura_entry};
use super::common::{
    classify_temp_location, is_app_bundle_exe, should_heal, volume_is_read_only,
};
use super::quote::{shell_single_quote, windows_quote};
use super::windows::same_path;
use super::*;

// 사용자 범위 mcpServers의 command만 추출하고 프로젝트 범위는 제외한다.
#[test]
fn claude_json_detection() {
    assert_eq!(
        claude_json_kura_command(r#"{"mcpServers":{"kura":{"command":"/a/kura-mcp"}}}"#),
        Some("/a/kura-mcp".to_string())
    );
    assert_eq!(
        claude_json_kura_command(r#"{"mcpServers":{"playwright":{}}}"#),
        None
    );
    assert_eq!(
        claude_json_kura_command(r#"{"mcpServers":{"kura":{}}}"#),
        None
    );
    assert_eq!(
        claude_json_kura_command(r#"{"projects":{"/a":{"mcpServers":{"kura":{"command":"x"}}}}}"#),
        None
    );
    assert_eq!(claude_json_kura_command("{}"), None);
    assert_eq!(claude_json_kura_command("broken"), None);
}

// 원복용 스냅숏은 command가 없는 항목도 유지하고 null·부재는 None을 반환한다.
#[test]
fn claude_json_entry_snapshot() {
    let json = r#"{"mcpServers":{"kura":{"type":"stdio","command":"/a/kura-mcp","args":[]}}}"#;
    let entry = claude_json_kura_entry(json).expect("항목이 있어야 한다");
    assert_eq!(entry["command"], "/a/kura-mcp");
    assert_eq!(entry["type"], "stdio");
    assert!(claude_json_kura_entry(r#"{"mcpServers":{"kura":{}}}"#).is_some());
    assert_eq!(
        claude_json_kura_entry(r#"{"mcpServers":{"kura":null}}"#),
        None
    );
    assert_eq!(claude_json_kura_entry(r#"{"mcpServers":{}}"#), None);
    assert_eq!(claude_json_kura_entry("{}"), None);
}

// App Translocation과 읽기 전용 /Volumes 마운트만 임시 위치로 판정한다.
#[test]
fn temp_location_detection() {
    use std::path::Path;
    let ro = |_: &Path| true;
    let rw = |_: &Path| false;
    assert!(classify_temp_location(
        Path::new(
            "/private/var/folders/ab/xyz/T/AppTranslocation/UUID/d/Kura.app/Contents/MacOS/kura"
        ),
        rw,
    ));
    assert!(classify_temp_location(
        Path::new("/var/folders/ab/xyz/T/AppTranslocation/UUID/d/Kura.app/Contents/MacOS/kura"),
        rw,
    ));
    assert!(classify_temp_location(
        Path::new("/Volumes/Kura 0.1.2/Kura.app/Contents/MacOS/kura"),
        ro,
    ));
    assert!(!classify_temp_location(
        Path::new("/Volumes/외장SSD/Applications/Kura.app/Contents/MacOS/kura"),
        rw,
    ));
    assert!(!classify_temp_location(
        Path::new("/Applications/Kura.app/Contents/MacOS/kura"),
        ro,
    ));
    assert!(!classify_temp_location(
        Path::new("/Users/a/Applications/Kura.app/Contents/MacOS/kura"),
        rw,
    ));
    assert!(!classify_temp_location(
        Path::new("/Users/a/src/kura/src-tauri/target/debug/kura"),
        rw,
    ));
}

// 임시 실행 중 설치본과 실행 버전 불일치 감지를 검증한다.
#[test]
fn installed_version_mismatch_detection() {
    use std::path::{Path, PathBuf};
    let mcp: PathBuf = "/Applications/Kura.app/Contents/MacOS/kura-mcp".into();
    let reads = |v: &'static str| move |_: &Path| Some(v.to_string());

    assert_eq!(
        classify_installed_mismatch(false, Some(&mcp), "0.2.1", reads("0.2.0")),
        None
    );
    assert_eq!(
        classify_installed_mismatch(true, Some(&mcp), "0.2.1", reads("0.2.0")),
        Some("0.2.0".to_string())
    );
    assert_eq!(
        classify_installed_mismatch(true, Some(&mcp), "0.2.1", reads("0.2.1")),
        None
    );
    assert_eq!(
        classify_installed_mismatch(true, None, "0.2.1", reads("0.2.0")),
        None
    );
    assert_eq!(
        classify_installed_mismatch(true, Some(&mcp), "0.2.1", |_: &Path| None),
        None
    );
    assert_eq!(
        classify_installed_mismatch(true, Some(Path::new("/kura-mcp")), "0.2.1", reads("0.2.0")),
        None
    );
}

// plutil 기반 번들 버전 읽기 스모크 테스트.
#[test]
fn bundle_version_smoke() {
    use std::path::Path;
    assert_eq!(bundle_short_version(Path::new("/no/such/App.app")), None);
    let installed = Path::new("/Applications/Kura.app");
    if installed.is_dir() {
        let v = bundle_short_version(installed).expect("설치된 앱은 버전이 읽혀야 한다");
        assert!(
            v.chars().next().is_some_and(|c| c.is_ascii_digit()),
            "버전 같지 않은 값: {v}"
        );
    }
}

// 사라진 경로·임시 위치·다른 번들의 kura-mcp 등록만 자가 복구 대상으로 판정한다.
#[cfg(not(windows))]
#[test]
fn heal_only_dead_temp_or_other_bundle() {
    use std::path::Path;
    let ours = Path::new("/Applications/Kura.app/Contents/MacOS/kura-mcp");
    let alive = |_: &Path| true;
    let dead = |_: &Path| false;
    let not_temp = |_: &Path| false;
    let temp = |_: &Path| true;

    assert!(!should_heal(ours.to_str().unwrap(), ours, alive, not_temp));
    assert!(should_heal(
        "/Users/a/Desktop/Kura.app/Contents/MacOS/kura-mcp",
        ours,
        dead,
        not_temp
    ));
    assert!(should_heal(
        "/Users/a/old/target/release/kura-mcp",
        ours,
        dead,
        not_temp
    ));
    assert!(should_heal(
        "/Volumes/Kura 0.4.3/Kura.app/Contents/MacOS/kura-mcp",
        ours,
        alive,
        temp
    ));
    assert!(should_heal(
        "/Users/a/Applications/Kura.app/Contents/MacOS/kura-mcp",
        ours,
        alive,
        not_temp
    ));
    assert!(!should_heal(
        "/Users/a/src/kura/target/debug/kura-mcp",
        ours,
        alive,
        not_temp
    ));
    assert!(!should_heal(
        "/usr/local/bin/my-kura-wrapper",
        ours,
        dead,
        not_temp
    ));
    assert!(!should_heal("", ours, dead, not_temp));
}

#[cfg(windows)]
#[test]
fn heal_only_dead_or_other_install_windows() {
    use std::path::Path;
    let ours = Path::new(r"C:\Program Files\Kura\kura-mcp.exe");
    let alive = |_: &Path| true;
    let dead = |_: &Path| false;
    let not_temp = |_: &Path| false;

    assert!(!should_heal(ours.to_str().unwrap(), ours, alive, not_temp));
    assert!(!should_heal(
        "c:/program files/kura/KURA-MCP.exe",
        ours,
        alive,
        not_temp
    ));
    assert!(should_heal(
        r"C:\Users\a\old\kura-mcp.exe",
        ours,
        dead,
        not_temp
    ));
    assert!(should_heal(
        r"C:\Users\a\old\KURA-MCP.EXE",
        ours,
        dead,
        not_temp
    ));
    assert!(!should_heal(
        r"C:\Users\a\src\kura\target\debug\kura-mcp.exe",
        ours,
        alive,
        not_temp
    ));
    assert!(!should_heal(
        r"C:\Users\a\bin\my-kura-wrapper.cmd",
        ours,
        dead,
        not_temp
    ));
    assert!(!should_heal("", ours, dead, not_temp));
}

#[test]
fn app_bundle_exe_detection() {
    use std::path::Path;
    assert!(is_app_bundle_exe(Path::new(
        "/Applications/Kura.app/Contents/MacOS/kura"
    )));
    assert!(!is_app_bundle_exe(Path::new("/a/target/debug/kura")));
    assert!(!is_app_bundle_exe(Path::new(
        "/Applications/Kura.app/Contents/Resources/kura"
    )));
    assert!(!is_app_bundle_exe(Path::new("/kura")));
}

// 셸 작은따옴표 이스케이프가 JSON과 내부 따옴표를 안전하게 감싸는지 검증한다.
#[test]
fn restore_command_quoting() {
    assert_eq!(
        shell_single_quote(r#"{"command":"/a/kura-mcp"}"#),
        r#"'{"command":"/a/kura-mcp"}'"#
    );
    assert_eq!(
        shell_single_quote("/Users/a/it's here/kura-mcp"),
        r#"'/Users/a/it'\''s here/kura-mcp'"#
    );
    assert_eq!(
        windows_quote(r"C:\Program Files\Kura\kura-mcp.exe").as_deref(),
        Some(r#""C:\Program Files\Kura\kura-mcp.exe""#)
    );
    for unsafe_val in [
        r#"a"b"#,
        "$env:PATH",
        "a`nb",
        "%TEMP%",
        "line1\nline2",
        r"C:\Program Files\",
    ] {
        assert_eq!(windows_quote(unsafe_val), None, "{unsafe_val:?}");
    }
}

// 대소문자·구분자·`\\?\` 접두사·중복/끝 슬래시만 다른 등록은 같은 설치본이다.
#[test]
fn windows_paths_compare_loosely() {
    let ours = r"C:\Users\홍길동\AppData\Local\Kura\kura-mcp.exe";
    assert!(same_path("c:/users/홍길동/appdata/local/kura/KURA-MCP.exe", ours));
    assert!(same_path(r"\\?\C:\Users\홍길동\\AppData\Local\Kura\kura-mcp.exe", ours));
    assert!(same_path(r"C:\Users\홍길동\AppData\Local\Kura\", r"c:/users/홍길동/appdata/local/kura"));
    assert!(same_path(r"\\server\share\kura-mcp.exe", r"\\SERVER\\share/kura-mcp.exe"));
    assert!(same_path(r"\\?\UNC\server\share\kura-mcp.exe", r"\\server\share\kura-mcp.exe"));
    assert!(!same_path(r"C:\Users\a\AppData\Local\Kura\kura-mcp.exe", ours));
}

// statfs 기반 읽기 전용 볼륨 판정 스모크 테스트.
#[test]
fn volume_read_only_smoke() {
    use std::path::Path;
    assert!(!volume_is_read_only(Path::new("/Applications")));
    assert!(!volume_is_read_only(Path::new("/no/such/path/anywhere")));
}

// spawn_heal 복구 루프는 기본 대상(Antigravity)의 죽은 경로는 고치되 ~/.cursor/mcp.json은 수정하지 않는다.
#[test]
fn spawn_heal_leaves_cursor_mcp_json_untouched() {
    use super::common::test_home;
    use serde_json::Value;
    use std::path::Path;

    #[cfg(windows)]
    const MCP: &str = r"C:\Program Files\Kura\kura-mcp.exe";
    #[cfg(not(windows))]
    const MCP: &str = "/Applications/Kura.app/Contents/MacOS/kura-mcp";
    #[cfg(windows)]
    const GONE_MCP: &str = r"C:\gone\Kura\kura-mcp.exe";
    #[cfg(not(windows))]
    const GONE_MCP: &str = "/gone/Kura.app/Contents/MacOS/kura-mcp";
    let home = test_home::use_temp("heal-no-cursor");
    let stale_json = serde_json::json!({
        "mcpServers": {
            "kura": {
                "command": GONE_MCP,
                "args": [],
                "env": { "KURA_AGENT": "cursor" }
            }
        }
    })
    .to_string();
    let cursor_dir = home.path.join(".cursor");
    std::fs::create_dir_all(&cursor_dir).unwrap();
    let cursor_cfg = cursor_dir.join("mcp.json");
    std::fs::write(&cursor_cfg, &stale_json).unwrap();

    let ag_dir = home.path.join(".gemini/config");
    std::fs::create_dir_all(&ag_dir).unwrap();
    let ag_cfg = ag_dir.join("mcp_config.json");
    let ag_stale = serde_json::json!({
        "mcpServers": {
            "kura": {
                "command": GONE_MCP,
                "args": [],
                "env": { "KURA_AGENT": "antigravity" }
            }
        }
    })
    .to_string();
    std::fs::write(&ag_cfg, ag_stale).unwrap();

    let logs = super::heal_clients(Path::new(MCP));
    assert_eq!(logs.len(), 1);
    let ag_after: Value = serde_json::from_str(&std::fs::read_to_string(&ag_cfg).unwrap()).unwrap();
    assert_eq!(ag_after["mcpServers"]["kura"]["command"], MCP);
    assert_eq!(std::fs::read_to_string(&cursor_cfg).unwrap(), stale_json);
}
