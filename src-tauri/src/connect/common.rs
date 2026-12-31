// AI 연결 공통 — 임시 실행 위치·설치본 경로·버전 판정, 자가 복구 판정, 버전 폴더 정렬, 공통 안내 문구.

use super::ConnectError;
use crate::i18n::{tf, ts};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

/// 현재 사용자 홈 폴더(테스트에서는 스레드 로컬 임시 홈으로 오버라이드한다).
pub(super) fn home_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = test_home::get() {
        return Some(dir);
    }
    dirs::home_dir()
}

/// 실행 파일 옆 MCP 사이드카 이름.
#[cfg(windows)]
pub(super) const MCP_BIN_NAME: &str = "kura-mcp.exe";
#[cfg(not(windows))]
pub(super) const MCP_BIN_NAME: &str = "kura-mcp";

/// 복구 명령에 값을 그대로 보여도 되는 환경변수(비밀이 아닌 설정).
const PUBLIC_ENV: [&str; 3] = [kura_shared::agent::AGENT_ENV, "KURA_CHAIN_ID", "KURA_LANG"];

pub(super) fn env_is_public(key: &str) -> bool {
    PUBLIC_ENV.contains(&key)
}

/// 경로의 파일 이름이 우리 사이드카인지 확인한다(래퍼 스크립트는 우리 것인지 알 수 없어 제외).
pub(super) fn is_mcp_bin_name(path: &Path) -> bool {
    #[cfg(windows)]
    {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(MCP_BIN_NAME))
    }
    #[cfg(not(windows))]
    {
        path.file_name().is_some_and(|n| n == MCP_BIN_NAME)
    }
}

/// 등록된 명령과 우리 실행 파일이 같은 경로인지 확인한다(Windows는 대소문자·구분자 차이를 무시).
pub(super) fn same_exe_path(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    return super::windows::same_path(a, b);
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// 임시 실행 위치(App Translocation 또는 읽기 전용 /Volumes 마운트)인지 판정한다.
/// 외장 디스크의 정상 설치를 배제하지 않도록 /Volumes는 읽기 전용 볼륨만 임시로 간주한다.
pub(super) fn classify_temp_location(
    p: &Path,
    volume_is_read_only: impl Fn(&Path) -> bool,
) -> bool {
    // /var는 /private/var의 심볼릭 링크이므로 둘 다 검사한다.
    let s = p.to_string_lossy();
    if s.starts_with("/private/var/folders/") || s.starts_with("/var/folders/") {
        return true;
    }
    s.starts_with("/Volumes/") && volume_is_read_only(p)
}

/// 경로가 속한 파일시스템이 읽기 전용 마운트(MNT_RDONLY)인지 확인한다(조회 실패 시 false).
#[cfg(target_os = "macos")]
pub(super) fn volume_is_read_only(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(c.as_ptr(), &mut fs) };
    rc == 0 && (fs.f_flags & libc::MNT_RDONLY as u32) != 0
}

#[cfg(not(target_os = "macos"))]
pub(super) fn volume_is_read_only(_p: &Path) -> bool {
    false
}

pub(super) fn path_is_temp_location(p: &Path) -> bool {
    classify_temp_location(p, volume_is_read_only)
}

/// 설치된 Kura.app 내 kura-mcp 경로를 `/Applications` → `~/Applications` 순으로 찾는다.
#[cfg(target_os = "macos")]
fn installed_mcp_path() -> Option<PathBuf> {
    let mut apps = vec![PathBuf::from("/Applications/Kura.app")];
    if let Some(h) = dirs::home_dir() {
        apps.push(h.join("Applications/Kura.app"));
    }
    apps.into_iter()
        .map(|a| a.join("Contents/MacOS").join(MCP_BIN_NAME))
        .find(|p| p.is_file())
}

#[cfg(not(target_os = "macos"))]
fn installed_mcp_path() -> Option<PathBuf> {
    None
}

/// 등록 가능한 kura-mcp 절대 경로와 임시 위치 실행 여부를 반환한다.
/// 임시 위치에서 실행 중이면 사라질 경로 대신 설치본 경로로 해석한다.
pub(super) fn registerable_mcp_path() -> (Option<PathBuf>, bool) {
    let Ok(exe) = std::env::current_exe() else {
        return (None, false);
    };
    if path_is_temp_location(&exe) {
        return (installed_mcp_path(), true);
    }
    let p = exe.parent().map(|d| d.join(MCP_BIN_NAME));
    (p.filter(|p| p.is_file()), false)
}

/// `/usr/bin/plutil`로 앱 번들의 `CFBundleShortVersionString`을 읽는다(PATH 오염 방지 및 바이너리 plist 지원).
#[cfg(target_os = "macos")]
pub(super) fn bundle_short_version(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn bundle_short_version(_app: &Path) -> Option<String> {
    None
}

/// 임시 위치 실행 중 해석된 설치본의 버전이 현재 실행 버전과 다르면 설치본 버전을 반환한다.
pub(super) fn classify_installed_mismatch(
    temp_location: bool,
    mcp_path: Option<&Path>,
    running_version: &str,
    read_version: impl Fn(&Path) -> Option<String>,
) -> Option<String> {
    if !temp_location {
        return None;
    }
    let app = mcp_path?.parent()?.parent()?.parent()?;
    let installed = read_version(app)?;
    (installed != running_version).then_some(installed)
}

/// 실행 파일이 `.app/Contents/MacOS/` 번들 내부인지 확인한다.
pub(super) fn is_app_bundle_exe(exe: &Path) -> bool {
    let Some(macos) = exe.parent() else {
        return false;
    };
    let Some(contents) = macos.parent() else {
        return false;
    };
    let Some(app) = contents.parent() else {
        return false;
    };
    macos.file_name().is_some_and(|n| n == "MacOS")
        && contents.file_name().is_some_and(|n| n == "Contents")
        && app.extension().is_some_and(|e| e == "app")
}

/// Windows 정식 설치 폴더(`%LOCALAPPDATA%\Kura` · `%ProgramFiles%\Kura`) 아래 실행 파일인지 확인한다.
#[cfg(windows)]
fn is_windows_installed_exe(exe: &Path) -> bool {
    let Some(parent) = exe.parent() else {
        return false;
    };
    let parent_str = parent.to_string_lossy();
    ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("Kura"))
        .any(|dir| super::windows::same_path(&parent_str, &dir.to_string_lossy()))
}

/// 기존 등록을 현재 설치본으로 자가 복구할지 판정한다.
/// 파일명이 `kura-mcp`이면서 존재하지 않거나, 임시 위치이거나, 다른 설치 번들을 가리킬 때만 복구한다
/// (살아 있는 번들 외 개발 경로·래퍼 스크립트는 사람이 고른 것이라 건드리지 않는다).
pub(super) fn should_heal(
    old: &str,
    ours: &Path,
    exists: impl Fn(&Path) -> bool,
    is_temp: impl Fn(&Path) -> bool,
) -> bool {
    let same = same_exe_path(old, &ours.to_string_lossy());
    let old = Path::new(old);
    if same || old == ours || !is_mcp_bin_name(old) {
        return false;
    }
    #[cfg(windows)]
    let other_install = is_windows_installed_exe(old);
    #[cfg(not(windows))]
    let other_install = false;
    !exists(old) || is_temp(old) || is_app_bundle_exe(old) || other_install
}

/// 자가 복구가 고칠 현재 설치본의 kura-mcp 경로(정식 설치본·비임시 위치에서만).
/// 개발 빌드가 켜질 때마다 사용자의 등록을 `target/debug`로 끌고 가지 않게 한다.
pub(super) fn heal_target() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "macos")]
    let installed = is_app_bundle_exe(&exe) && !path_is_temp_location(&exe);
    #[cfg(target_os = "windows")]
    let installed = is_windows_installed_exe(&exe);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let installed = false;
    if !installed {
        return None;
    }
    Some(exe.parent()?.join(MCP_BIN_NAME)).filter(|p| p.is_file())
}

/// `dir` 바로 아래 폴더를 버전 숫자 내림차순으로 정렬한다(글자 순이면 2.1.9가 2.1.334보다 앞선다).
/// 앞의 `v`는 떼고 보며(nvm의 `v22.1.0`), 숫자가 아닌 조각은 0으로 본다.
#[cfg(any(not(windows), test))]
pub(super) fn dirs_by_version_desc(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut vers: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    vers.sort_by_key(|p| std::cmp::Reverse(version_key(p)));
    vers
}

#[cfg(any(not(windows), test))]
pub(super) fn version_key(p: &Path) -> Vec<u64> {
    p.file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            n.trim_start_matches('v')
                .split('.')
                .map(|x| x.parse().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// JSON 등록 항목의 env에 `KURA_AGENT=<id>`가 있는지 확인한다.
pub(super) fn entry_has_agent(entry: &serde_json::Value, id: &str) -> bool {
    entry
        .get("env")
        .and_then(|e| e.get(kura_shared::agent::AGENT_ENV))
        .and_then(|v| v.as_str())
        == Some(id)
}

pub(super) fn bare(message: String) -> ConnectError {
    ConnectError {
        message,
        restore_command: None,
    }
}

/// 같은 AI 등록이 겹치면 기다리지 않고 바로 알린다(CLI가 걸리면 수십 초를 쥘 수 있다).
pub(super) fn try_guard(
    lock: &'static std::sync::Mutex<()>,
) -> Result<std::sync::MutexGuard<'static, ()>, ConnectError> {
    match lock.try_lock() {
        Ok(g) => Ok(g),
        // 앞선 등록이 패닉했어도 보호 대상은 외부 파일이라 잠금만 되찾는다.
        Err(std::sync::TryLockError::Poisoned(e)) => Ok(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => Err(bare(
            ts!(
                "다른 등록 작업이 진행 중입니다. 잠시 뒤 다시 눌러 주십시오.",
                "Another registration is in progress. Try again in a moment."
            )
            .into(),
        )),
    }
}

/// 등록할 kura-mcp 경로가 없을 때의 안내.
pub(super) fn missing_mcp_message(temp: bool) -> String {
    if temp {
        // 마운트 해제·재실행 시 무효화되는 임시 경로 등록을 차단한다.
        return ts!(
            "앱이 임시 위치(디스크 이미지 등)에서 실행 중이라 등록할 경로가 없습니다. \
             Kura 를 응용 프로그램 폴더로 옮겨서 실행한 뒤 다시 연결하십시오.",
            "The app is running from a temporary location (a disk image, for example), so \
             there's no path worth registering. Move Kura to your Applications folder, \
             open it from there, and connect again."
        )
        .into();
    }
    ts!(
        "이 빌드에 kura-mcp 가 없습니다. 앱을 다시 설치해 보십시오.",
        "This build has no kura-mcp. Try reinstalling the app."
    )
    .into()
}

/// CLI를 찾지 못했을 때의 안내.
pub(super) fn missing_cli_message(name: &str) -> String {
    tf!(
        "{name} 명령을 찾지 못했습니다. 아래 수동 등록 명령을 터미널에서 실행하십시오.",
        "Couldn't find the {name} command. Run the manual command below in a terminal."
    )
}

/// 등록 경로를 확정한다(없으면 임시 위치 여부에 맞는 안내).
pub(super) fn require_mcp() -> Result<PathBuf, ConnectError> {
    let (mcp, temp) = registerable_mcp_path();
    mcp.ok_or_else(|| bare(missing_mcp_message(temp)))
}

#[cfg(test)]
pub(super) mod test_home {
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local!(static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) });

    pub(in crate::connect) fn get() -> Option<PathBuf> {
        HOME.with(|h| h.borrow().clone())
    }

    pub(in crate::connect) struct Guard {
        pub(in crate::connect) path: PathBuf,
        prev: Option<PathBuf>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            HOME.with(|h| {
                let mut cur = h.borrow_mut();
                if cur.as_ref() == Some(&self.path) {
                    *cur = self.prev.take();
                }
            });
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    pub(in crate::connect) fn use_temp(tag: &str) -> Guard {
        let r: u64 = rand::random();
        let path = std::env::temp_dir().join(format!("kura-connect-home-{tag}-{r:016x}"));
        std::fs::create_dir_all(&path).unwrap();
        let prev = HOME.with(|h| h.borrow_mut().replace(path.clone()));
        Guard { path, prev }
    }
}
