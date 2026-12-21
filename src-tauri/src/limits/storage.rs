use super::ledger::{self, SpendFileV2};
use crate::i18n::ts;
use crate::store::jigap_dir;
use std::fs;
use std::path::PathBuf;

pub(super) fn spend_path(chain_id: u64) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(crate::policy::chain_file_name(chain_id, "spend")))
}

pub(super) fn read_ledger(path: &std::path::Path, today: u64) -> Result<SpendFileV2, String> {
    let raw = match fs::read_to_string(path) {
        Ok(t) => Some(Ok(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Err(())),
    };
    let mtime = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() / 86_400);
    judge_spend(raw, mtime, today).ok_or_else(|| {
        ts!(
            "사용액 장부를 읽지 못해 결제를 차단했습니다.",
            "Payments are blocked because the spending ledger couldn't be read."
        )
        .to_string()
    })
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
        Some(Err(())) => {}
    }
    mtime_day.is_some_and(|d| d < today).then(fresh)
}
