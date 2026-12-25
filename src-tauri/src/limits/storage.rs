use super::ledger::{self, SpendFileV2};
use crate::i18n::ts;
use crate::integrity::{Check, WriteErr};
use crate::store::data_dir;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

pub(super) struct LoadedLedger {
    pub(super) file: SpendFileV2,
    /// 기준점 불일치로 방금 내역에서 다시 세웠다면, 합계에 실제로 포함된 예약 id 집합.
    pub(super) recovered_counted: Option<HashSet<String>>,
    /// 디스크에 기존 장부 파일이 있었는지(최초 쓰기 `NotDurable` 복구 구분용).
    pub(super) existed: bool,
}

pub(super) fn spend_path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(crate::policy::chain_file_name(chain_id, "spend")))
}

pub(super) fn read_ledger(chain_id: u64, today: u64) -> Result<SpendFileV2, String> {
    read_ledger_loaded(chain_id, today).map(|l| l.file)
}

pub(super) fn read_ledger_loaded(chain_id: u64, today: u64) -> Result<LoadedLedger, String> {
    let path = &spend_path(chain_id)?;
    let bytes = match fs::read(path) {
        Ok(b) => Some(Ok(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Err(())),
    };
    let check = match &bytes {
        Some(Ok(b)) => crate::integrity::check(path, Some(b))?,
        None | Some(Err(())) => crate::integrity::check(path, None)?,
    };
    if check == Check::Broken
        || (check == Check::Fresh
            && bytes.is_none()
            && has_today_history_or_unreadable(chain_id, today))
    {
        return recover(chain_id, today);
    }
    let existed = bytes.is_some();
    let raw = bytes.map(|r| r.and_then(|b| String::from_utf8(b).map_err(|_| ())));
    let mtime = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() / 86_400);
    let file = judge_spend(raw, mtime, today).ok_or_else(unreadable)?;
    Ok(LoadedLedger {
        file,
        recovered_counted: None,
        existed,
    })
}

/// 장부 파일과 키체인 기준점이 함께 지워져도 오늘 결제 내역이 남아 있거나 내역을 못 읽으면 최초 실행으로 보지 않는다.
fn has_today_history_or_unreadable(chain_id: u64, today: u64) -> bool {
    let Ok(owner) = crate::wallet::identity::current_root_owner() else {
        return false;
    };
    match crate::history::reserved::reserved_on(chain_id, &owner, today) {
        Ok(rows) => !rows.is_empty(),
        Err(()) => true,
    }
}

fn unreadable() -> String {
    ts!(
        "사용액 장부를 읽지 못해 결제를 차단했습니다.",
        "Payments are blocked because the spending ledger couldn't be read."
    )
    .to_string()
}

/// 기준점과 어긋난 장부는 버리고 내역의 예약 표지로 당일 누계를 다시 센다.
fn recover(chain_id: u64, today: u64) -> Result<LoadedLedger, String> {
    eprintln!("[limits] 사용액 장부가 기준점과 달라 내역으로 다시 셉니다");
    let (file, counted) = super::recover::rebuild(chain_id, today).map_err(|_| unreadable())?;
    // 다시 센 장부를 기준점과 함께 남겨야 자동 승인 멈춤이 그날로 끝나고, 조회마다 내역을 다시 읽지 않는다.
    if let Err(e) = persist_recovered(chain_id, &file) {
        eprintln!("[limits] 다시 센 사용액 장부를 저장하지 못했습니다: {e}");
    }
    Ok(LoadedLedger {
        file,
        recovered_counted: Some(counted),
        existed: false,
    })
}

/// 바깥에서 바뀐 사본의 해시는 기준점에 끼우지 않고 다시 센 내용으로만 교체한다.
fn persist_recovered(chain_id: u64, file: &SpendFileV2) -> Result<(), String> {
    let path = spend_path(chain_id)?;
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    crate::integrity::commit_replace(
        &path,
        json.as_bytes(),
        || durable_write(&path, json.as_bytes()),
        |e| e,
    )
}

/// 기준점을 좁히기 전에 파일이 디스크에 내려가야 전원 장애 뒤 거짓 «변조» 가 생기지 않는다.
pub(super) fn durable_write(path: &PathBuf, bytes: &[u8]) -> Result<(), WriteErr<String>> {
    match crate::store::write_atomic_durable(path, bytes) {
        Ok(()) => Ok(()),
        Err(crate::store::DurableError::NotWritten(e)) => Err(WriteErr::NotWritten(e)),
        Err(crate::store::DurableError::NotDurable(e)) => Err(WriteErr::Uncertain(e)),
    }
}

/// 장부를 쓰기 전에 기준점을 함께 옮긴다.
pub(super) fn write_anchored<E>(
    path: &std::path::Path,
    bytes: &[u8],
    write: impl FnOnce() -> Result<(), WriteErr<E>>,
    store_err: impl Fn(String) -> E,
) -> Result<(), E> {
    crate::integrity::commit(path, bytes, write, store_err)
}

pub(super) fn judge_spend(
    raw: Option<Result<String, ()>>,
    mtime_day: Option<u64>,
    today: u64,
) -> Option<SpendFileV2> {
    let fresh = || SpendFileV2 {
        v: 2,
        by_owner: Default::default(),
        legacy_floor: None,
        recovered_day: None,
    };
    match raw {
        None => return Some(fresh()),
        Some(Ok(text)) => {
            if let Ok(file) = ledger::parse_spend_file(&text, today) {
                return Some(file);
            }
            // 여러 지갑의 장부나 미래 날짜는 수정 시각만으로 초기화하지 않는다.
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if v.get("v").is_some()
                    || v.get("by_owner").is_some()
                    || v["day"].as_u64().is_some_and(|d| d > today)
                {
                    return None;
                }
            }
        }
        // 읽기 권한 박탈·I/O 오류는 수정 시각과 무관하게 절대 0으로 초기화하지 않는다.
        Some(Err(())) => return None,
    }
    mtime_day.is_some_and(|d| d < today).then(fresh)
}
