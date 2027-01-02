// Windows CLI 탐색 — 사용자 폴더와 알려진 설치 위치·PATH에서 후보를 모으고 설치 경로를 비교한다.
// `where`는 현재 폴더까지 뒤져 바꿔치기에 약하므로 쓰지 않고, 같은 PATH를 절대 경로만 골라 직접 훑는다.

#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::path::{Component, Path, PathBuf, Prefix};

/// CLI 설치 위치의 기준 폴더(`%USERPROFILE%` · `%APPDATA%` · `%LOCALAPPDATA%`).
/// 회사 정책으로 옮긴 로밍 폴더도 따라가도록 홈에서 조립하지 않고 시스템에 묻는다.
#[cfg(windows)]
#[derive(Default)]
pub(super) struct UserDirs {
    pub(super) home: Option<PathBuf>,
    pub(super) roaming: Option<PathBuf>,
    pub(super) local: Option<PathBuf>,
}

#[cfg(windows)]
impl UserDirs {
    pub(super) fn current() -> Self {
        Self {
            home: dirs::home_dir(),
            roaming: dirs::config_dir(),
            local: dirs::data_local_dir(),
        }
    }
}

/// CLI 후보 순서: 공식 설치 스크립트 위치 → npm 전역 → WinGet → PATH.
/// Kura를 켠 뒤 설치한 CLI는 이미 받은 PATH에 없으므로 알려진 위치를 먼저 본다.
#[cfg(windows)]
pub(super) fn cli_candidates(
    name: &str,
    dirs: &UserDirs,
    native: &[Option<PathBuf>],
    path: Option<OsString>,
) -> Vec<PathBuf> {
    let (exe, cmd) = (format!("{name}.exe"), format!("{name}.cmd"));
    let mut out: Vec<PathBuf> = native.iter().flatten().map(|d| d.join(&exe)).collect();
    if let Some(roaming) = &dirs.roaming {
        out.push(roaming.join("npm").join(&cmd));
    }
    if let Some(local) = &dirs.local {
        out.push(local.join(r"Microsoft\WinGet\Links").join(&exe));
    }
    if let Some(path) = path {
        for dir in std::env::split_paths(&path)
            .filter(|d| d.is_absolute() && !is_unc_path(d) && !is_store_alias_dir(d))
        {
            out.push(dir.join(&exe));
            out.push(dir.join(&cmd));
        }
    }
    out
}

/// UNC 네트워크 경로는 외부 SMB 접속과 원격 실행을 막기 위해 제외한다.
#[cfg(windows)]
pub(super) fn is_unc_path(dir: &Path) -> bool {
    matches!(
        dir.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// 스토어 앱 실행 별칭 폴더인지 확인한다.
/// 데스크톱 앱이 CLI와 같은 이름(`Claude.exe`)의 별칭을 여기에 두므로 CLI로 오인하지 않게 뺀다.
#[cfg(windows)]
fn is_store_alias_dir(dir: &Path) -> bool {
    normalized(&dir.to_string_lossy())
        .trim_end_matches('\\')
        .ends_with(r"\microsoft\windowsapps")
}

/// 대소문자와 구분자 방향이 달라도 같은 Windows 경로로 본다.
#[cfg(any(windows, test))]
pub(super) fn same_path(a: &str, b: &str) -> bool {
    normalized(a) == normalized(b)
}

#[cfg(any(windows, test))]
fn normalized(path: &str) -> String {
    let slash = path.replace('/', "\\");
    let (unc, body) = if let Some(rest) = slash
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| slash.strip_prefix(r"\\?\unc\"))
    {
        (true, rest)
    } else if let Some(rest) = slash.strip_prefix(r"\\?\") {
        (false, rest)
    } else if slash.starts_with(r"\\") {
        (true, slash.as_str())
    } else {
        (false, slash.as_str())
    };
    let mut out = String::with_capacity(body.len() + 2);
    let rest = if unc {
        out.push_str(r"\\");
        body.trim_start_matches('\\')
    } else {
        body
    };
    let mut prev_sep = false;
    for ch in rest.chars() {
        if ch == '\\' {
            if !prev_sep {
                out.push('\\');
                prev_sep = true;
            }
        } else {
            out.extend(ch.to_lowercase());
            prev_sep = false;
        }
    }
    while out.len() > 1 && out.ends_with('\\') && !out.ends_with(":\\") {
        out.pop();
    }
    out
}
