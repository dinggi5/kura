// 신뢰 주소(화이트리스트) — 자율 결제 가드.
// 사용자가 비밀번호로 승인한 수신 주소만 학습해 두고, auto_trusted_only 활성 시
// 해당 주소로만 자율 결제를 허용한다.

use serde::Serialize;
use std::fs;
use std::path::PathBuf;

use crate::chain::active_chain;
use crate::i18n::{tf, ts};
use crate::policy;
use crate::store::{jigap_dir, write_json};

// 테스트넷에서 학습한 주소가 메인넷 자율 결제를 통과하지 않도록 체인별로 분리한다.
fn trusted_path_for(chain_id: u64) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::chain_file_name(chain_id, "trusted")))
}

/// 조회·판정용 읽기. 실패 시 빈 목록을 반환해 자율 결제가 닫히도록(fail-closed) 한다.
fn read_trusted_for(chain_id: u64) -> Vec<String> {
    read_trusted_checked_for(chain_id).unwrap_or_default()
}

/// 수정용 읽기. 파일 부재는 빈 목록, 읽기·파싱 실패는 Err로 반환해
/// 손상된 목록을 덮어쓰거나 철회가 조용히 무효화되는 것을 막는다.
fn read_trusted_checked_for(chain_id: u64) -> Result<Vec<String>, String> {
    let path = trusted_path_for(chain_id)?;
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// UI가 조회한 체인과 현재 활성 체인이 일치하는지 검증해 다른 체인 목록이 수정되는 것을 막는다.
fn verify_trusted_chain(active_chain_id: u64, expected_chain_id: u64) -> Result<(), String> {
    if active_chain_id != expected_chain_id {
        return Err(ts!(
            "설정을 연 뒤 네트워크가 바뀌어 신뢰 주소를 철회하지 않았어요. 목록을 다시 불러왔으니 확인 후 다시 시도해 주세요.",
            "The network changed after you opened Settings, so nothing was removed. The list has been refreshed — check it and try again."
        )
        .into());
    }
    Ok(())
}

/// 설정 UI용 신뢰 주소 스냅샷(소속 chain_id 포함).
#[derive(Serialize)]
pub(crate) struct TrustedAddrs {
    pub chain_id: u64,
    pub addrs: Vec<String>,
}

/// EIP-55 대소문자 차이를 무시하기 위해 소문자로 정규화한다.
fn normalize_addr(addr: &str) -> String {
    addr.trim().to_lowercase()
}

/// 빈 값과 중복을 제외하고 목록에 추가한다. 변경 시 true.
fn add_trusted(list: &mut Vec<String>, addr: &str) -> bool {
    let a = normalize_addr(addr);
    if a.is_empty() || list.contains(&a) {
        return false;
    }
    list.push(a);
    true
}

/// 학습과 철회의 읽기-수정-쓰기 경합으로 철회가 되돌려지지 않도록 직렬화한다(GUI 단일 쓰기 주체).
static TRUSTED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn trusted_guard() -> std::sync::MutexGuard<'static, ()> {
    TRUSTED_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 사용자가 비밀번호로 승인한 수신 주소를 신뢰 목록에 추가한다(기록 실패는 무시).
pub(crate) fn record_trusted(addr: &str) {
    let _g = trusted_guard();
    let chain_id = active_chain().chain_id;
    let Ok(mut list) = read_trusted_checked_for(chain_id) else {
        return; // 손상된 목록을 덮어쓰지 않고 학습만 건너뛴다.
    };
    if add_trusted(&mut list, addr) {
        if let Ok(p) = trusted_path_for(chain_id) {
            let _ = write_json(p, &list);
        }
    }
}

pub(crate) fn is_trusted(addr: &str) -> bool {
    read_trusted_for(active_chain().chain_id).contains(&normalize_addr(addr))
}

/// 이 주소가 신뢰 목록에 있는지 반환한다.
#[tauri::command]
pub(crate) fn is_trusted_addr(to: String) -> bool {
    is_trusted(&to)
}

/// 현재 체인의 신뢰 주소 목록을 반환한다.
#[tauri::command]
pub(crate) fn get_trusted_addrs() -> TrustedAddrs {
    let chain_id = active_chain().chain_id;
    TrustedAddrs {
        chain_id,
        addrs: read_trusted_for(chain_id),
    }
}

/// 목록에서 주소를 제거한다. 변경 시 true.
fn remove_trusted(list: &mut Vec<String>, addr: &str) -> bool {
    let a = normalize_addr(addr);
    let before = list.len();
    list.retain(|x| x != &a);
    list.len() != before
}

/// 신뢰 주소를 철회한다. 조회 시점의 `chain_id`가 현재 활성 체인과 다르면 거절한다.
#[tauri::command]
pub(crate) fn remove_trusted_addr(to: String, chain_id: u64) -> Result<TrustedAddrs, String> {
    let _g = trusted_guard();
    let active = active_chain().chain_id;
    verify_trusted_chain(active, chain_id)?;
    let mut list = read_trusted_checked_for(active).map_err(|e| {
        tf!(
            "신뢰 주소 목록을 읽지 못해 지우지 못했어요: {e}",
            "Couldn't read the trusted-address list, so nothing was removed: {e}"
        )
    })?;
    if remove_trusted(&mut list, &to) {
        write_json(trusted_path_for(active)?, &list)?;
    }
    Ok(TrustedAddrs {
        chain_id: active,
        addrs: list,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 대소문자·공백을 정규화하고 중복 및 빈 값을 무시한다.
    #[test]
    fn trusted_list_normalizes_and_dedupes() {
        let mut list = Vec::new();
        assert!(add_trusted(&mut list, "0xAbCd1234"));
        assert!(!add_trusted(&mut list, "0xabcd1234"));
        assert!(!add_trusted(&mut list, "  0xABCD1234  "));
        assert!(!add_trusted(&mut list, ""));
        assert_eq!(list, vec!["0xabcd1234"]);
        assert!(list.contains(&normalize_addr("0xAbCd1234")));
    }

    // 정규화된 주소로 제거하고 미등록·빈 값은 무시한다.
    #[test]
    fn trusted_remove_normalizes() {
        let mut list = vec!["0xabcd1234".to_string(), "0xeeff5678".to_string()];
        assert!(remove_trusted(&mut list, "  0xABCD1234  "));
        assert_eq!(list, vec!["0xeeff5678"]);
        assert!(!remove_trusted(&mut list, "0x없는주소"));
        assert!(!remove_trusted(&mut list, ""));
        assert_eq!(list, vec!["0xeeff5678"]);
    }

    // 체인 불일치 시 신뢰 철회를 거절한다.
    #[test]
    fn trusted_revoke_rejects_chain_mismatch() {
        assert!(verify_trusted_chain(8453, 8453).is_ok());
        assert!(verify_trusted_chain(84_532, 8453).is_err());
    }
}
