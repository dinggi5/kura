// AI 연결 로컬 감지·임시 위치 판정·Claude Code 등록 및 자가 복구 단위 테스트.

use super::detect::{
    claude_json_kura_command, claude_json_kura_entry, claude_support_dir, classify_temp_location,
    ext_settings_disabled, kura_ext_dir, manifest_is_kura, registered_cli_entry,
    volume_is_read_only,
};
use super::register::{is_app_bundle_exe, shell_single_quote, should_heal};
use super::*;

// manifest의 name이 정확히 "kura"일 때만 일치한다.
#[test]
fn manifest_detection() {
    assert!(manifest_is_kura(r#"{"name":"kura","version":"0.1.2"}"#));
    assert!(!manifest_is_kura(r#"{"name":"kura-fake"}"#));
    assert!(!manifest_is_kura(r#"{"version":"1.0"}"#));
    assert!(!manifest_is_kura("not json"));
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
        claude_json_kura_command(
            r#"{"projects":{"/a":{"mcpServers":{"kura":{"command":"x"}}}}}"#
        ),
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
    assert!(should_heal("/Users/a/Desktop/Kura.app/Contents/MacOS/kura-mcp", ours, dead, not_temp));
    assert!(should_heal("/Users/a/old/target/release/kura-mcp", ours, dead, not_temp));
    assert!(should_heal("/Volumes/Kura 0.4.3/Kura.app/Contents/MacOS/kura-mcp", ours, alive, temp));
    assert!(should_heal("/Users/a/Applications/Kura.app/Contents/MacOS/kura-mcp", ours, alive, not_temp));
    assert!(!should_heal("/Users/a/src/kura/target/debug/kura-mcp", ours, alive, not_temp));
    assert!(!should_heal("/usr/local/bin/my-kura-wrapper", ours, dead, not_temp));
    assert!(!should_heal("", ours, dead, not_temp));
}

// 실제 claude CLI의 add-json 재등록 시 args·env 보존을 검증한다(CLAUDE_CONFIG_DIR 격리, --test-threads=1 필요).
#[test]
#[ignore]
fn reregister_json_real() {
    let Some(cli) = find_claude_cli() else {
        eprintln!("claude CLI 없음 — 건너뜀");
        return;
    };
    let dir = std::env::temp_dir().join(format!("kura-heal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("CLAUDE_CONFIG_DIR", &dir);
    let old = r#"{"type":"stdio","command":"/gone/Kura.app/Contents/MacOS/kura-mcp","args":["--x"],"env":{"KURA_X":"1"}}"#;
    let seeded = Command::new(&cli)
        .args(["mcp", "add-json", "--scope", "user", "kura", old])
        .output()
        .unwrap();
    assert!(seeded.status.success(), "{}", String::from_utf8_lossy(&seeded.stderr));
    let entry = registered_cli_entry().expect("심은 항목이 읽혀야 한다");
    let mut next = entry.clone();
    next["command"] = serde_json::Value::String("/Applications/Kura.app/Contents/MacOS/kura-mcp".into());
    if let Err(e) = reregister(&cli, AddWith::Json(next.to_string())) {
        panic!("{}", e.message);
    }
    let after = registered_cli_entry().expect("다시 등록된 항목");
    assert_eq!(after["command"], "/Applications/Kura.app/Contents/MacOS/kura-mcp");
    assert_eq!(after["env"]["KURA_X"], "1");
    assert_eq!(after["args"][0], "--x");
    let _ = std::fs::remove_dir_all(&dir);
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
    assert!(is_app_bundle_exe(Path::new("/Applications/Kura.app/Contents/MacOS/kura")));
    assert!(!is_app_bundle_exe(Path::new("/a/target/debug/kura")));
    assert!(!is_app_bundle_exe(Path::new("/Applications/Kura.app/Contents/Resources/kura")));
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
