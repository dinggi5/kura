// AI 연결 파일 유틸 — 크기 제한 읽기, 신뢰 실행 파일 검사, 심볼릭 링크 해석, 변경 검사 원자적 교체.

use crate::i18n::ts;
use std::io::Read;
use std::path::{Path, PathBuf};

/// 최대 `max` 바이트까지만 읽는다(넘으면 InvalidData). 남의 설정 파일이 비정상적으로 커도 메모리를 지킨다.
pub(super) fn read_limited(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let f = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    f.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file too large",
        ));
    }
    Ok(buf)
}

pub(super) fn read_to_string_limited(path: &Path, max: u64) -> std::io::Result<String> {
    String::from_utf8(read_limited(path, max)?)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// 외부 CLI 실행 전 안전성 검사 — 절대 경로의 일반 파일이고 실행 가능해야 한다.
/// Unix에서는 실행 비트와 파일·부모 디렉터리(심볼릭 링크 실경로 포함)의 전역 쓰기 금지까지 검증한다.
#[cfg(unix)]
pub(super) fn is_trusted_executable(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if !p.is_absolute() {
        return false;
    }
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let mode = meta.mode();
    if mode & 0o111 == 0 || mode & 0o002 != 0 {
        return false;
    }
    let parent_ok = |path: &Path| -> bool {
        path.parent()
            .and_then(|d| std::fs::metadata(d).ok())
            .is_some_and(|pm| pm.mode() & 0o002 == 0)
    };
    if !parent_ok(p) {
        return false;
    }
    match std::fs::canonicalize(p) {
        Ok(real) => real == p || parent_ok(&real),
        Err(_) => false,
    }
}

/// 외부 CLI 실행 전 안전성 검사(Windows) — 로컬 절대 경로·일반 파일·실행 확장자(`.exe`/`.cmd`/`.bat`/`.com`) 및
/// 파일·부모 디렉터리(심볼릭 링크 실경로 포함)의 NTFS DACL 비전역 쓰기를 검증한다.
#[cfg(windows)]
pub(super) fn is_trusted_executable(p: &Path) -> bool {
    use super::dacl_windows::is_path_private;
    use super::windows::{is_unc_path, same_path};
    if !p.is_absolute() || is_unc_path(p) {
        return false;
    }
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let ext_ok = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case("exe")
            || e.eq_ignore_ascii_case("cmd")
            || e.eq_ignore_ascii_case("bat")
            || e.eq_ignore_ascii_case("com")
    });
    if !ext_ok {
        return false;
    }
    if !is_path_private(p) || !p.parent().is_some_and(is_path_private) {
        return false;
    }
    match std::fs::canonicalize(p) {
        Ok(real) => {
            !is_unc_path(&real)
                && (same_path(&real.to_string_lossy(), &p.to_string_lossy())
                    || (is_path_private(&real) && real.parent().is_some_and(is_path_private)))
        }
        Err(_) => false,
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn is_trusted_executable(_p: &Path) -> bool {
    false
}

/// 심볼릭 링크(dotfiles 관리 등)면 링크 끝의 실제 파일 경로를 돌려준다.
/// 끊어진 링크는 canonicalize가 실패하므로 링크가 가리키는 자리를 돌려준다.
pub(super) fn resolve_target_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| match std::fs::read_link(path) {
        Ok(t) if t.is_absolute() => t,
        Ok(t) => path.parent().map(|d| d.join(&t)).unwrap_or(t),
        Err(_) => path.to_path_buf(),
    })
}

/// 같은 폴더의 무작위 임시 파일(`create_new`)에 먼저 쓰고 동기화한 뒤, 교체 직전에 대상이
/// 그 사이 바뀌지 않았는지 다시 확인하고 교체한다. 기존 파일 권한을 그대로 옮긴다.
/// `expected_old`가 `None`(신규 생성)이면 `hard_link`로 만들어 그 사이 생긴 파일을 절대 덮지 않는다.
pub(super) fn write_replace_checked(
    real: &Path,
    expected_old: Option<&[u8]>,
    text: &str,
) -> Result<(), String> {
    use std::io::Write;
    let dir = real.parent().ok_or_else(|| "no parent".to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let r: u64 = rand::random();
    let tmp = dir.join(format!(".{name}.kura.{}.{r:016x}.tmp", std::process::id()));
    let write_tmp = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        #[cfg(unix)]
        if let Ok(meta) = std::fs::metadata(real) {
            f.set_permissions(meta.permissions())?;
        }
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })();
    if let Err(e) = write_tmp {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let conflict = || {
        ts!(
            "설정 파일이 그 사이 바뀌었습니다. 다시 시도해 주십시오.",
            "The config file changed in the meantime. Please try again."
        )
        .to_string()
    };
    let res = match expected_old {
        Some(exp) => match std::fs::read(real) {
            Ok(cur) if cur == exp => crate::store::rename_atomic(&tmp, real).map_err(|e| e.to_string()),
            _ => Err(conflict()),
        },
        None => match std::fs::hard_link(&tmp, real) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(conflict()),
            Err(e) => Err(e.to_string()),
        },
    };
    if res.is_err() || expected_old.is_none() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}
