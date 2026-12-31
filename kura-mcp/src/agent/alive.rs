// 에이전트 생존 표시(`~/.kura/agents/<id>.alive.json`). MCP 사이드카와 워커 데몬이 같은 형식을 쓴다.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{load_in, wanted_id, AGENTS_DIR};
#[cfg(unix)]
use super::O_NOFOLLOW;
use super::env_value;

static LAST_AGENT_ALIVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

pub(super) fn alive_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(AGENTS_DIR).join(format!("{id}.alive.json"))
}

/// 에이전트 생존 표시를 원자적으로 쓴다. 폴더는 지갑 앱이 만들므로 없으면 건너뛴다.
pub(super) fn write_alive_in(dir: &Path, raw: Option<&str>, now: u64) -> std::io::Result<bool> {
    let Ok(Some(id)) = wanted_id(raw) else {
        return Ok(false);
    };
    let agents = dir.join(AGENTS_DIR);
    if !fs::symlink_metadata(&agents).is_ok_and(|m| m.is_dir()) {
        return Ok(false);
    }
    let keyed = matches!(load_in(dir, raw), Ok(Some(_)));
    let body = serde_json::json!({ "ts": now, "keyed": keyed }).to_string();
    let tmp = agents.join(format!(".{id}.alive.{}.tmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(O_NOFOLLOW);
    }
    let written = opts.open(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(body.as_bytes())
    });
    match written.and_then(|()| kura_shared::rename_atomic(&tmp, &alive_path(dir, id))) {
        Ok(()) => Ok(true),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// MCP 하트비트 주기마다 호출한다(`KURA_AGENT`가 유효할 때만 쓴다).
pub fn write_alive() {
    let raw = env_value();
    let Ok(dir) = crate::wallet::data_dir() else {
        return;
    };
    if matches!(
        write_alive_in(&dir, raw.as_deref(), crate::payment::now_secs()),
        Ok(true)
    ) {
        let prev = {
            let mut g = LAST_AGENT_ALIVE_DIR
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let prev = g.as_ref().filter(|p| p.as_path() != dir.as_path()).cloned();
            *g = Some(dir);
            prev
        };
        if let Some(old_dir) = prev {
            clear_alive_in(&old_dir, raw.as_deref());
        }
    }
}

pub(super) fn clear_alive_in(dir: &Path, raw: Option<&str>) {
    if let Ok(Some(id)) = wanted_id(raw) {
        let _ = fs::remove_file(alive_path(dir, id));
    }
}

/// MCP 종료 시 생존 표시를 지운다(실행 중 폴더가 바뀌었으면 이전 폴더 기록도 정리).
pub fn clear_alive() {
    let raw = env_value();
    let last = LAST_AGENT_ALIVE_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(ref dir) = last {
        clear_alive_in(dir, raw.as_deref());
    }
    if let Ok(dir) = crate::wallet::data_dir() {
        if last.as_ref() != Some(&dir) {
            clear_alive_in(&dir, raw.as_deref());
        }
    }
}

/// 환경변수 대신 지정한 id로 생존 표시를 쓴다(워커 데몬 하트비트).
pub fn write_alive_for(id: &str) {
    if let Ok(dir) = crate::wallet::data_dir() {
        let _ = write_alive_in(&dir, Some(id), crate::payment::now_secs());
    }
}

/// 지정한 id의 생존 표시를 지운다(워커 데몬 종료).
pub fn clear_alive_for(id: &str) {
    if let Ok(dir) = crate::wallet::data_dir() {
        clear_alive_in(&dir, Some(id));
    }
}
