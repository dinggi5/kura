// 결제 IPC 원자 파일 쓰기와 x402 정산 기록 영속화.
// 0600 권한·rename 원자 교체·OS 파일 잠금으로 다중 프로세스 경합과 유실을 방지한다.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::tf;

use super::{now_secs, settlements_path};

/// x402 정산 결과 1건(GUI가 읽어 내역의 `"signed"` 항목을 nonce로 매칭해 갱신).
#[derive(Serialize, Deserialize)]
struct Settlement {
    nonce: String,
    tx: String,
    success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    authorizer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_owner: Option<String>,
    /// 에이전트 키가 서명한 조달 영수증(구버전 지갑 앱은 모르는 칸이라 무시한다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<kura_shared::SignedNote>,
}

/// 정산 기록 1건의 입력. 영수증은 본문을 끝까지 받은 뒤에야 붙일 수 있어 따로 받는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettlementRecord {
    pub chain_id: u64,
    pub nonce: String,
    pub tx: String,
    pub success: bool,
    pub authorizer: Option<String>,
    pub root_owner: Option<String>,
}

/// 원자 쓰기용 고유 임시 파일 경로(PID + 프로세스 내 원자 순번).
/// 동시 작성자가 같은 임시 파일을 덮어써 내용이 섞이는 경합을 방지한다.
fn unique_tmp(path: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()))
}

/// 임시 파일에 쓴 뒤 rename으로 원자 교체한다(별도 프로세스의 부분 읽기 방지).
/// 디렉터리 0700 / 파일 0600 권한으로 GUI의 `store::write_atomic`과 일치시킨다.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    replace_file(path, bytes, false)
}

fn replace_file(path: &Path, bytes: &[u8], sync: bool) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)
            .map_err(|e| tf!("폴더를 만들지 못했습니다: {e}", "Couldn't create the folder: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = unique_tmp(path);
    write_file_private(&tmp, bytes, sync)?;
    kura_shared::rename_atomic(&tmp, path)
        .map_err(|e| tf!("파일을 교체하지 못했습니다: {e}", "Couldn't replace the file: {e}"))
}

fn write_file_private(path: &Path, bytes: &[u8], sync: bool) -> Result<(), String> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .and_then(|mut file| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(bytes)?;
            if sync {
                file.sync_all()?;
            }
            Ok(())
        })
        .map_err(|e| tf!("파일을 저장하지 못했습니다: {e}", "Couldn't save the file: {e}"))
}

/// x402 정산 결과를 체인별 `x402_settlements` 파일에 추가한다(nonce로 GUI 내역과 매칭).
pub fn record_settlement(
    chain_id: u64,
    nonce: &str,
    tx: &str,
    success: bool,
    authorizer: Option<&str>,
    root_owner: Option<&str>,
) -> Result<(), String> {
    record_settlement_receipt(
        &SettlementRecord {
            chain_id,
            nonce: nonce.into(),
            tx: tx.into(),
            success,
            authorizer: authorizer.map(str::to_owned),
            root_owner: root_owner.map(str::to_owned),
        },
        None,
    )
}

/// 지정 데이터 폴더의 정산 기록 파일에 영수증과 함께 한 건으로 추가한다.
pub(crate) fn record_settlement_receipt_in(
    dir: &Path,
    r: &SettlementRecord,
    receipt: Option<kura_shared::SignedNote>,
) -> Result<(), String> {
    let path = dir.join(crate::policy::chain_file_name(
        r.chain_id,
        "x402_settlements",
    ));
    append_settlement(
        &path,
        Settlement {
            nonce: r.nonce.clone(),
            tx: r.tx.clone(),
            success: r.success,
            authorizer: r.authorizer.clone(),
            root_owner: r.root_owner.clone(),
            receipt,
        },
    )
}

/// 정산 결과를 영수증과 함께 한 건으로 추가한다.
pub(crate) fn record_settlement_receipt(
    r: &SettlementRecord,
    receipt: Option<kura_shared::SignedNote>,
) -> Result<(), String> {
    let path = settlements_path(r.chain_id)?;
    append_settlement(
        &path,
        Settlement {
            nonce: r.nonce.clone(),
            tx: r.tx.clone(),
            success: r.success,
            authorizer: r.authorizer.clone(),
            root_owner: r.root_owner.clone(),
            receipt,
        },
    )
}

fn append_settlement(path: &PathBuf, entry: Settlement) -> Result<(), String> {
    // 다중 MCP 프로세스의 동시 정산 기록 유실을 막기 위해 OS 파일 잠금으로 읽기-수정-쓰기를 직렬화한다.
    let lock_path = path.with_extension("lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| {
            tf!(
                "정산 기록을 잠그지 못했습니다: {e}",
                "Couldn't lock the settlement record: {e}"
            )
        })?;
    lock.lock().map_err(|e| {
        tf!(
            "정산 기록을 잠그지 못했습니다: {e}",
            "Couldn't lock the settlement record: {e}"
        )
    })?;
    // 손상·읽기 실패 파일을 빈 목록으로 덮어쓰면 미수거 정산 기록이 유실되므로 별도 이름으로 옮긴 뒤 새로 쓴다.
    let mut list: Vec<Settlement> = match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                set_aside(path)?;
                Vec::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            set_aside(path)?;
            Vec::new()
        }
    };
    list.push(entry);
    let json = serde_json::to_string(&list).map_err(|e| {
        tf!(
            "정산 기록을 직렬화하지 못했습니다: {e}",
            "Couldn't serialize the settlement record: {e}"
        )
    })?;
    replace_file(path, json.as_bytes(), true)
}

/// 읽지 못한 정산 파일을 `<이름>.broken.<초>.<pid>`로 격리한다.
fn set_aside(path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let aside = path.with_file_name(format!(
        "{name}.broken.{}.{}",
        now_secs(),
        std::process::id()
    ));
    fs::rename(path, aside).map_err(|e| {
        tf!(
            "정산 기록을 읽지 못했고 옆으로 치우지도 못했습니다: {e}",
            "Couldn't read the settlement record or set it aside: {e}"
        )
    })
}
