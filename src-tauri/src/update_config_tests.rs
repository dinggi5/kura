// 업데이터 권한·배포 설정 회귀 검사 — 두 OS가 같은 검증 키와 같은 가드를 쓰는지 확인한다.

use serde_json::Value;

fn conf() -> Value {
    serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json 파싱")
}

fn windows_conf() -> Value {
    serde_json::from_str(include_str!("../tauri.windows.conf.json"))
        .expect("tauri.windows.conf.json 파싱")
}

#[test]
fn webview_has_no_updater_permission() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("updater"), "{}", path.display());
        seen += 1;
    }
    assert!(seen > 0);
    for conf in [conf(), windows_conf()] {
        assert!(conf["app"]["security"]["capabilities"].is_null());
        assert!(conf["app"]["withGlobalTauri"].is_null());
    }
}

#[test]
fn updater_verifies_one_key_over_https() {
    let conf = conf();
    let updater = conf["plugins"]["updater"].as_object().unwrap();
    assert!(updater.keys().all(|k| !k.starts_with("dangerous")));
    assert!(!updater["pubkey"].as_str().unwrap().is_empty());
    assert_eq!(
        updater["endpoints"],
        serde_json::json!([
            "https://github.com/dinggi5/kura/releases/latest/download/latest.json"
        ])
    );
    assert_eq!(
        updater["windows"],
        serde_json::json!({ "installMode": "passive" })
    );
    // Windows 전용 설정이 검증 키나 엔드포인트를 따로 두면 두 OS의 신뢰 기준이 갈린다.
    assert!(windows_conf()["plugins"].is_null());
}

#[test]
fn windows_bundle_is_a_per_user_installer_signed_elsewhere() {
    let conf = conf();
    let win = &conf["bundle"]["windows"];
    assert_eq!(win["nsis"]["installMode"], "currentUser");
    assert_eq!(win["nsis"]["installerHooks"], "windows/hooks.nsh");
    assert_eq!(win["webviewInstallMode"]["type"], "embedBootstrapper");
    let over = windows_conf();
    assert_eq!(over["bundle"]["targets"], serde_json::json!(["nsis"]));
    // 업데이트 서명 키는 CI에 없다. NSIS 설치본이 곧 업데이트 파일이며 서명은 릴리스하는 맥에서 붙인다.
    assert_eq!(over["bundle"]["createUpdaterArtifacts"], false);
}
