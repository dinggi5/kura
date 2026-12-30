// 거래 내역 내보내기 — 활성 계정·현재 네트워크의 내역을 CSV 또는 인쇄용 정산서로 저장한다.
// 형식 규칙은 kura-shared(`export`·`statement`)가 정본이고, 여기서는 읽기·저장·열기만 맡는다.

use super::{history_path_for, read_history_checked, redact_details, HistoryRead};
use crate::i18n::{lang, tf, ts, Lang};
use crate::policy::export::{
    export_csv, export_pending, export_projects, export_rows, local_datetime, ExportFilter,
};
use crate::policy::statement::{statement_html, StatementMeta};
use crate::policy::HistoryEntry;
use crate::store::{data_dir, now_secs};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

/// 활성 계정의 보낸 내역 전체(보관 파일 포함)와 입금을 합친 목록.
pub(super) fn full_history() -> Result<(crate::wallet::Account, Vec<HistoryEntry>), String> {
    let acc = crate::wallet::active_account()?;
    let owner = acc.address.trim().to_string();
    if owner.is_empty() {
        return Err(ts!(
            "현재 계정 주소를 확인하지 못했습니다",
            "Couldn't determine the active account address"
        )
        .into());
    }
    let path = history_path_for(acc.index)?;
    // 본 파일이 손상됐으면 보낸 돈이 빠진 정산서가 정상처럼 나오지 않게 멈춘다.
    if matches!(read_history_checked(&path), HistoryRead::Unreadable) {
        return Err(ts!(
            "거래 내역 파일을 읽지 못해 내보내지 않았습니다",
            "Couldn't read the history file, so nothing was exported"
        )
        .into());
    }
    let mut sent = crate::policy::read_sent_history(&path, usize::MAX, &owner);
    // 보관 이동 중 멈추면 같은 항목이 본 파일과 보관 파일에 함께 남는다. 본 파일 쪽을 남긴다.
    let mut seen = std::collections::HashSet::new();
    sent.retain(|e| e.id.is_empty() || seen.insert(e.id.clone()));
    let list =
        crate::policy::merge_received(redact_details(sent), &crate::deposits::read_deposits());
    Ok((acc, list))
}

/// 그 시각의 지역 UTC 오프셋(초). 서머타임이 바뀌는 날짜도 항목마다 맞게 적는다.
#[cfg(unix)]
fn local_offset(ts: u64) -> i64 {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r 은 넘긴 버퍼에만 쓰고, 실패하면 null 을 돌려준다.
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if ok {
        tm.tm_gmtoff
    } else {
        0
    }
}

/// 그 시각의 지역 UTC 오프셋(초). Windows 시간대·서머타임 규칙을 적용한다.
#[cfg(windows)]
fn local_offset(ts: u64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };

    const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    const TICKS_PER_SEC: u64 = 10_000_000;

    let Some(ticks) = ts
        .checked_add(WINDOWS_EPOCH_DIFF_SECS)
        .and_then(|s| s.checked_mul(TICKS_PER_SEC))
    else {
        return 0;
    };
    let utc_ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: FILETIME·SYSTEMTIME은 단순 POD 구조체이며 NULL 시간대 인자는 현재 시스템 시간대를 의미한다.
    let (ok, local_ft) = unsafe {
        let mut utc_st: SYSTEMTIME = std::mem::zeroed();
        let mut local_st: SYSTEMTIME = std::mem::zeroed();
        let mut local_ft: FILETIME = std::mem::zeroed();
        let ok = FileTimeToSystemTime(&utc_ft, &mut utc_st) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) != 0
            && SystemTimeToFileTime(&local_st, &mut local_ft) != 0;
        (ok, local_ft)
    };
    if !ok {
        return 0;
    }
    let local_ticks =
        (u64::from(local_ft.dwHighDateTime) << 32) | u64::from(local_ft.dwLowDateTime);
    let diff = i128::from(local_ticks) - i128::from(ticks);
    (diff / i128::from(TICKS_PER_SEC)) as i64
}

#[cfg(not(any(unix, windows)))]
fn local_offset(_ts: u64) -> i64 {
    0
}

fn address_names() -> BTreeMap<String, String> {
    crate::wallet::identity::current_root_owner()
        .map(|o| crate::address_book::book_for_owner(&o).names)
        .unwrap_or_default()
}

fn name_lookup(names: &BTreeMap<String, String>) -> impl Fn(&str) -> Option<String> + '_ {
    move |addr| names.get(&addr.to_ascii_lowercase()).cloned()
}

fn date_part(ts: u64) -> String {
    local_datetime(ts, local_offset(ts))[..10].to_string()
}

fn period_label(from: u64, to: u64) -> String {
    let start = if from == 0 {
        ts!("처음", "Beginning").to_string()
    } else {
        date_part(from)
    };
    // `to` 는 다음 기간의 시작이라 하루 전 날짜를 끝으로 적는다.
    let end = if to == 0 {
        date_part(now_secs())
    } else {
        date_part(to.saturating_sub(1))
    };
    format!("{start} – {end}")
}

/// 새 파일로만 쓴다. 이전에 내보낸 파일을 덮지 않고 다음 후보 폴더로 넘어간다.
fn save_new(stem: &str, ext: &str, body: &[u8]) -> Result<PathBuf, String> {
    let mut dirs = Vec::new();
    if let Some(d) = dirs::download_dir() {
        dirs.push(d.join("Kura"));
    }
    dirs.push(data_dir()?.join("exports"));
    let mut last = ts!("저장할 폴더가 없습니다", "No folder to save into").to_string();
    for dir in dirs {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            last = e.to_string();
            continue;
        }
        for n in 0..20u32 {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            let path = dir.join(format!("{stem}{suffix}.{ext}"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut f) => {
                    return f.write_all(body).map(|_| path).map_err(|e| {
                        tf!(
                            "파일을 쓰지 못했습니다: {e}",
                            "Couldn't write the file: {e}"
                        )
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    last = e.to_string();
                    break;
                }
            }
        }
    }
    Err(tf!(
        "내보낼 파일을 저장하지 못했습니다: {last}",
        "Couldn't save the export: {last}"
    ))
}

/// 내보내기 시트가 고를 수 있는 프로젝트 이름.
#[tauri::command]
pub(crate) fn get_export_projects() -> Result<Vec<String>, String> {
    Ok(export_projects(&full_history()?.1))
}

#[derive(Serialize)]
pub(crate) struct ExportResult {
    pub(crate) path: String,
    pub(crate) rows: usize,
    /// 돈이 나갔는지 아직 몰라 빠진 항목 수.
    pub(crate) pending: usize,
}

/// `kind` 는 `csv` 또는 `statement`. 기간은 `[from, to)` 유닉스 초, 0 은 끝 없음이다.
/// CSV 는 Finder 에서 파일을 보여 주고, 정산서는 기본 브라우저로 연다.
#[tauri::command]
pub(crate) fn export_history(
    kind: String,
    from: Option<u64>,
    to: Option<u64>,
    project: Option<String>,
) -> Result<ExportResult, String> {
    let (from, to) = (from.unwrap_or(0), to.unwrap_or(0));
    let project = project.unwrap_or_default();
    let (acc, list) = full_history()?;
    let rows = export_rows(
        &list,
        &ExportFilter {
            from,
            to,
            project: &project,
        },
    );
    let pending = export_pending(
        &list,
        &ExportFilter {
            from,
            to,
            project: &project,
        },
    );
    let names = address_names();
    let now = now_secs();
    let stamp = local_datetime(now, local_offset(now))
        .replace(' ', "-")
        .replace(':', "");
    let chain = crate::chain::active_chain();
    let path = match kind.as_str() {
        "csv" => {
            let body = export_csv(&rows, name_lookup(&names), local_offset);
            save_new(&format!("kura-history-{stamp}"), "csv", body.as_bytes())?
        }
        "statement" => {
            let period = period_label(from, to);
            let meta = StatementMeta {
                ko: lang() == Lang::Ko,
                account: &acc.address,
                account_label: &acc.label,
                chain: if chain.testnet {
                    "Base Sepolia"
                } else {
                    "Base"
                },
                explorer_tx: if chain.testnet {
                    "https://sepolia.basescan.org/tx/"
                } else {
                    "https://basescan.org/tx/"
                },
                period: &period,
                project: &project,
                generated_ts: now,
                pending,
            };
            let body = statement_html(&rows, &meta, name_lookup(&names), local_offset);
            save_new(&format!("kura-statement-{stamp}"), "html", body.as_bytes())?
        }
        _ => return Err(ts!("알 수 없는 내보내기 형식입니다", "Unknown export format").into()),
    };
    let shown = if kind == "csv" {
        tauri_plugin_opener::reveal_item_in_dir(&path)
    } else {
        tauri_plugin_opener::open_path(&path, None::<&str>)
    };
    if let Err(e) = shown {
        eprintln!("[export] 저장한 파일을 열지 못함: {e}");
    }
    Ok(ExportResult {
        path: path.display().to_string(),
        rows: rows.len(),
        pending,
    })
}
