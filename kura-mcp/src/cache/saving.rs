// 절약 기록(`savings[-체인].jsonl`). 캐시가 답할 때마다 한 줄 덧붙이고, 커지면 최근 것만 남긴다.
// 화면 요약용 기록이라 실패해도 응답을 막지 않는다.

use kura_shared::SavingEntry;
use std::fs;
use std::io::Write;
use std::path::Path;

/// 절약 기록·화면에 남길 URL. 쿼리와 인증정보에 든 키가 남지 않게 지운다.
pub fn display_url(raw: &str) -> String {
    let Ok(mut u) = reqwest::Url::parse(raw) else {
        return String::new();
    };
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.set_fragment(None);
    u.to_string()
}

fn keep_recent(path: &Path, since: u64) -> Result<(), String> {
    let text = fs::read(path).map_err(|e| e.to_string())?;
    let mut kept = String::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let Ok(e) = serde_json::from_str::<SavingEntry>(line) else {
            continue;
        };
        if e.ts >= since {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let dir = path.parent().ok_or("no parent")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad name")?;
    super::store::write_private(dir, name, kept.as_bytes()).map_err(|e| e.to_string())
}

/// 한 줄을 덧붙인다(0600). 파일이 `max_bytes`를 넘으면 `keep_secs` 안의 줄만 남겨 원자적으로 다시 쓴다.
pub fn append_saving_in(
    path: &Path,
    e: &SavingEntry,
    max_bytes: u64,
    keep_secs: u64,
) -> Result<(), String> {
    match path.symlink_metadata() {
        Ok(m) if !m.file_type().is_file() => return Err("not a regular file".into()),
        Ok(m) if m.len() > max_bytes => keep_recent(path, e.ts.saturating_sub(keep_secs))?,
        _ => {}
    }
    let mut line = serde_json::to_string(e).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut opts = fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|e| e.to_string())
}
