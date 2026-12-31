// GUI·MCP 하트비트 관리와 앱 번들 자동 깨우기.
// 승인 창을 띄울 수 있는 GUI 생존 상태를 확인하고 필요 시 `.app` 번들을 백그라운드로 실행한다.

use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
#[cfg(target_os = "macos")]
use std::time::Duration;

use super::io::write_atomic;
use super::{heartbeat_path, mcp_alive_path, now_secs};

static LAST_MCP_ALIVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// GUI 하트비트 유효 시간(초). 초과 시 앱 미실행으로 간주한다.
const ALIVE_SECS: u64 = 10;

/// 앱 번들 실행 후 하트비트 수신 대기 상한.
#[cfg(target_os = "macos")]
const WAKE_WAIT: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
pub(super) struct Heartbeat {
    ts: u64,
    /// WebView가 정상 응답해 승인 창을 띄울 수 있는지 여부(하위 호환 기본값 true).
    #[serde(default = "ui_ok_default")]
    pub(super) ui_ok: bool,
    #[serde(default)]
    capabilities: Vec<String>,
}

impl Heartbeat {
    pub(super) fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|s| s == capability)
    }
}

pub(super) fn require_taint_in(dir: &Path) -> Result<(), String> {
    if read_heartbeat_in(dir)
        .is_some_and(|h| h.ui_ok && h.supports(kura_shared::CAPABILITY_TAINT_V1))
    {
        return Ok(());
    }
    Err(crate::ts!(
        "외부 응답 출처 검사를 지원하는 지갑 앱으로 업데이트한 뒤 실행하십시오.",
        "Open an updated wallet app that supports external response tracking (taint-v1)."
    )
    .into())
}

/// 앱이 무인 자율 승인(`headless-auto-v1`)을 처리할 수 있는지 판별한다.
pub fn supports_headless_auto_in(dir: &Path) -> bool {
    read_heartbeat_in(dir)
        .is_some_and(|h| h.ui_ok && h.supports(kura_shared::CAPABILITY_HEADLESS_AUTO_V1))
}

pub fn supports_headless_auto() -> bool {
    crate::wallet::data_dir().is_ok_and(|d| supports_headless_auto_in(&d))
}

pub(super) fn require_headless_auto_in(dir: &Path) -> Result<(), String> {
    if supports_headless_auto_in(dir) {
        return Ok(());
    }
    Err(crate::ts!(
        "무인 자동 결제를 지원하는 지갑 앱으로 업데이트한 뒤 실행하십시오. 아무것도 결제하지 않았습니다.",
        "Open an updated wallet app that supports unattended autopay (headless-auto-v1). Nothing was paid."
    )
    .into())
}

fn ui_ok_default() -> bool {
    true
}

/// MCP 클라이언트 생존 하트비트를 기록한다(GUI 연결 상태 표시용).
pub fn write_mcp_heartbeat(client: &str) -> Result<(), String> {
    let dir = crate::wallet::data_dir()?;
    let body = serde_json::json!({ "ts": now_secs(), "client": client });
    write_atomic(&dir.join("mcp_alive.json"), body.to_string().as_bytes())?;
    let prev = {
        let mut g = LAST_MCP_ALIVE_DIR.lock().unwrap_or_else(|e| e.into_inner());
        let prev = g.as_ref().filter(|p| p.as_path() != dir.as_path()).cloned();
        *g = Some(dir);
        prev
    };
    if let Some(old_dir) = prev {
        let _ = fs::remove_file(old_dir.join("mcp_alive.json"));
    }
    Ok(())
}

/// MCP 종료 시 하트비트 파일을 삭제한다(실행 중 폴더가 바뀌었으면 이전 폴더 기록도 정리).
pub fn clear_mcp_heartbeat() {
    let last = LAST_MCP_ALIVE_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(ref dir) = last {
        let _ = fs::remove_file(dir.join("mcp_alive.json"));
    }
    if let Ok(p) = mcp_alive_path() {
        if last.as_ref().is_none_or(|d| d.join("mcp_alive.json") != p) {
            let _ = fs::remove_file(p);
        }
    }
}

/// 하트비트 신선도 판별(순수 함수).
pub(super) fn is_fresh(now: u64, beat: u64) -> bool {
    now.saturating_sub(beat) <= ALIVE_SECS
}

/// GUI 앱이 살아 있고 승인 창을 띄울 수 있는 상태(`ui_ok`)인지 판별한다.
pub fn app_alive() -> bool {
    read_heartbeat().is_some_and(|h| h.ui_ok)
}

fn read_heartbeat_in(dir: &Path) -> Option<Heartbeat> {
    let h: Heartbeat = fs::read_to_string(dir.join("app_alive.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())?;
    is_fresh(now_secs(), h.ts).then_some(h)
}

/// 신선한 하트비트를 읽는다(없거나 만료 시 None).
fn read_heartbeat() -> Option<Heartbeat> {
    let h: Heartbeat = heartbeat_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())?;
    is_fresh(now_secs(), h.ts).then_some(h)
}

/// 앱 프로세스는 실행 중이나 WebView가 무응답(`ui_ok == false`)인지 판별한다.
pub fn ui_stalled() -> bool {
    read_heartbeat().is_some_and(|h| !h.ui_ok)
}

/// 현재 실행 파일이 macOS `.app` 번들 내부에 있으면 해당 번들 경로를 반환한다.
#[cfg(any(target_os = "macos", test))]
pub(super) fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension().is_some_and(|e| e == "app");
    is_bundle.then(|| app.to_path_buf())
}

/// GUI 앱이 꺼져 있으면 현재 바이너리가 속한 `.app` 번들을 백그라운드(`open -g`)로 실행하고 하트비트를 기다린다.
/// 이미 실행 중이거나 WebView 무응답, 지갑 미생성·평문 상태, 번들 외부 실행이면 실행하지 않는다.
#[cfg(target_os = "macos")]
pub async fn ensure_app_alive() -> bool {
    if app_alive() {
        return true;
    }
    if ui_stalled() {
        return false;
    }
    if !crate::wallet::wallet_status().is_ok_and(|s| s.state == "encrypted") {
        return false;
    }
    let Some(app) = std::env::current_exe().ok().as_deref().and_then(bundle_of) else {
        return false;
    };
    // PATH 변조 방지를 위해 절대경로를 사용하고, MCP stdio 채널 보호를 위해 표준 입출력을 분리한다.
    let spawned = std::process::Command::new("/usr/bin/open")
        .arg("-g")
        .arg(&app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !spawned {
        return false;
    }
    eprintln!("[kura] 지갑 앱이 꺼져 있어 깨웠습니다: {}", app.display());
    let deadline = std::time::Instant::now() + WAKE_WAIT;
    while std::time::Instant::now() < deadline {
        if app_alive() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    app_alive()
}

/// 비-macOS 플랫폼은 GUI 자동 깨우기 없이 현재 하트비트만 확인한다.
#[cfg(not(target_os = "macos"))]
pub async fn ensure_app_alive() -> bool {
    app_alive()
}
