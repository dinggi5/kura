// AI 연결 로컬 감지·임시 위치 판정·Claude 데스크톱 확장·자가 복구 판정 단위 테스트.

use super::claude_code::{claude_json_kura_command, claude_json_kura_entry};
use super::common::{
    classify_temp_location, is_app_bundle_exe, shell_single_quote, should_heal, volume_is_read_only,
};
use super::desktop::{
    claude_support_dir, desktop_ext_disabled, desktop_ext_installed, ext_settings_disabled,
    kura_ext_dir, manifest_has_agent, manifest_is_kura,
};
use super::*;

// manifest의 name이 정확히 "kura"일 때만 일치한다.
#[test]
fn manifest_detection() {
    assert!(manifest_is_kura(r#"{"name":"kura","version":"0.1.2"}"#));
    assert!(!manifest_is_kura(r#"{"name":"kura-fake"}"#));
    assert!(!manifest_is_kura(r#"{"version":"1.0"}"#));
    assert!(!manifest_is_kura("not json"));
}

// 확장 manifest env의 KURA_AGENT가 정확히 "claude-desktop"일 때만 키 연결 확장으로 판정한다.
#[test]
fn manifest_agent_detection() {
    assert!(manifest_has_agent(
        r#"{"name":"kura","server":{"mcp_config":{"env":{"KURA_AGENT":"claude-desktop"}}}}"#
    ));
    assert!(!manifest_has_agent(
        r#"{"name":"kura","server":{"mcp_config":{"env":{}}}}"#
    ));
    assert!(!manifest_has_agent(
        r#"{"name":"kura","server":{"mcp_config":{"env":{"KURA_AGENT":"claude-code"}}}}"#
    ));
    assert!(!manifest_has_agent(r#"{"name":"kura"}"#));
    assert!(!manifest_has_agent("not json"));
}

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

// isEnabled가 명시적 false일 때만 비활성으로 판정한다.
#[test]
fn ext_disabled_detection() {
    assert!(ext_settings_disabled(r#"{"isEnabled": false}"#));
    assert!(!ext_settings_disabled(r#"{"isEnabled": true}"#));
    assert!(!ext_settings_disabled(r#"{}"#));
    assert!(!ext_settings_disabled(r#"{"isEnabled": "false"}"#));
    assert!(!ext_settings_disabled(""));
    assert!(!ext_settings_disabled("broken"));
}

// 사라진 경로·임시 위치·다른 번들의 kura-mcp 등록만 자가 복구 대상으로 판정한다.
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

// 로컬 Claude 확장 디렉터리·설정 감지 스모크 테스트.
#[test]
fn desktop_ext_smoke() {
    match kura_ext_dir() {
        Some(dir) => {
            assert!(desktop_ext_installed());
            let id = dir.file_name().unwrap().to_string_lossy().into_owned();
            let settings = claude_support_dir()
                .unwrap()
                .join("Claude Extensions Settings")
                .join(format!("{id}.json"));
            if let Ok(json) = std::fs::read_to_string(settings) {
                assert_eq!(desktop_ext_disabled(), ext_settings_disabled(&json));
            }
        }
        None => assert!(!desktop_ext_disabled()),
    }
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

    const MCP: &str = "/Applications/Kura.app/Contents/MacOS/kura-mcp";
    let home = test_home::use_temp("heal-no-cursor");
    let stale_json = serde_json::json!({
        "mcpServers": {
            "kura": {
                "command": "/gone/Kura.app/Contents/MacOS/kura-mcp",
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
    std::fs::write(
        &ag_cfg,
        r#"{"mcpServers":{"kura":{"command":"/gone/Kura.app/Contents/MacOS/kura-mcp","args":[],"env":{"KURA_AGENT":"antigravity"}}}}"#,
    )
    .unwrap();

    let logs = super::heal_clients(Path::new(MCP));
    assert_eq!(logs.len(), 1);
    let ag_after: Value = serde_json::from_str(&std::fs::read_to_string(&ag_cfg).unwrap()).unwrap();
    assert_eq!(ag_after["mcpServers"]["kura"]["command"], MCP);
    assert_eq!(std::fs::read_to_string(&cursor_cfg).unwrap(), stale_json);
}
