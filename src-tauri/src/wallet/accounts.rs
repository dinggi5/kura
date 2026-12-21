// HD 다중 계정 관리 — 활성 계정 조회, 계정별 파일명 규칙 및 계정 전환·추가·이름 변경 커맨드.

use super::crypto::decrypt_protected;
use super::storage::{read_encrypted, wallet_guard, write_encrypted};
use super::{pinned_account_index, status_of, Account, WalletStatus};
use crate::chain::chain_file;
use crate::i18n::ts;
use crate::policy::account_file_name;
use zeroize::Zeroizing;

/// 계정 라벨 최대 글자 수.
pub(super) const LABEL_MAX_CHARS: usize = 24;

/// 현재 작업의 대상 계정 인덱스(고정값 우선, 없으면 wallet.enc 활성 계정, 실패 시 0).
pub(crate) fn active_account_index() -> u32 {
    if let Some(i) = pinned_account_index() {
        return i;
    }
    read_encrypted()
        .map(|w| w.active_account().index)
        .unwrap_or(0)
}

/// 활성 계정(고정값 우선) 정보를 반환한다. 고정 인덱스가 지갑에 없으면 오류를 반환한다.
pub(crate) fn active_account() -> Result<Account, String> {
    let w = read_encrypted()?;
    let index = pinned_account_index().unwrap_or_else(|| w.active_account().index);
    w.accounts()
        .into_iter()
        .find(|a| a.index == index)
        .ok_or_else(|| {
            ts!(
                "이 지갑에 없는 계정입니다",
                "That account doesn't exist in this wallet"
            )
            .to_string()
        })
}

/// 계정별로 분리되는 데이터 파일 이름(현재 내역 파일만 분리).
/// 계정 0 은 기존 이름을 유지하고 그 외는 `-a{n}` 접미를 붙인다(MCP 와 동일한 규칙).
/// 한도 장부와 신뢰 주소는 계정 추가로 가드레일이 우회되지 않도록 계정 공용으로 둔다.
pub(crate) fn account_file(stem: &str) -> String {
    account_file_name(&chain_file(stem), active_account_index())
}

/// 승인 대기 중인 결제 요청이 있으면 계정 전환·추가를 차단한다.
/// 단, 전환 경합으로 어긋난 요청의 각인 계정(`target`)으로 복귀하는 전환은 허용한다.
fn ensure_no_pending_payment(target: Option<u32>) -> Result<(), String> {
    if let Some(req) = crate::ipc::live_request() {
        if target != Some(crate::ipc::request_account_index(&req)) {
            return Err(ts!(
                "승인 대기 중인 결제가 있습니다. 먼저 처리한 뒤 계정을 바꾸십시오.",
                "A payment is waiting for approval. Handle it first, then switch accounts."
            )
            .into());
        }
    }
    Ok(())
}

/// 다음 HD 인덱스(최대 인덱스 + 1)로 새 계정을 파생하고 활성 계정으로 전환한다.
#[tauri::command]
pub(crate) fn add_account(password: String) -> Result<WalletStatus, String> {
    let password = Zeroizing::new(password);
    let _permit = crate::finance::wallet_mutation()?;
    ensure_no_pending_payment(None)?;
    update_accounts(&password, true)
}

#[tauri::command]
pub(crate) fn verify_wallet_accounts(password: String) -> Result<WalletStatus, String> {
    let password = Zeroizing::new(password);
    let permit = crate::finance::wallet_mutation()?;
    let status = update_accounts(&password, false)?;
    crate::session::clear();
    crate::finance::FINANCE_GATE.bump_wallet_epoch(&permit);
    Ok(status)
}

fn update_accounts(password: &str, add: bool) -> Result<WalletStatus, String> {
    let mut original = read_encrypted()?;
    let decrypted = decrypt_protected(&original, password)?;
    if decrypted.protection == super::protection::WalletProtection::Legacy {
        let prepared = original.prepare_v4(password, &decrypted)?;
        original = crate::seal::upgrade_legacy(&original, prepared, &decrypted.phrase)?;
    }
    let phrase = decrypted.phrase;
    let _g = wallet_guard();
    let mut w = read_encrypted()?;
    if original.fingerprint() != w.fingerprint() {
        return Err(crate::finance::GateError::WalletChanged.user_message());
    }
    if add {
        let list = w.accounts();
        let next = list
            .iter()
            .map(|a| a.index)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .filter(|i| *i < (1 << 31))
            .ok_or_else(super::protection::damaged)?;

        // 구버전 파일의 accounts 에는 계정 0 이 없을 수 있으므로 정규화 목록을 기준으로 갱신한다.
        let mut accounts = list;
        accounts.push(Account {
            index: next,
            address: String::new(),
            label: String::new(),
        });
        w.accounts = accounts;
        w.active = next;
    }
    w.derive_and_sign_accounts(&phrase)?;
    if add {
        ensure_no_pending_payment(None)?;
    }
    write_encrypted(&w)?;
    drop(_g);
    Ok(status_of(&w))
}

/// 활성 계정을 변경한다(존재하지 않는 인덱스는 거부).
#[tauri::command]
pub(crate) fn switch_account(index: u32) -> Result<WalletStatus, String> {
    let _permit = crate::finance::wallet_mutation()?;
    let _g = wallet_guard();
    ensure_no_pending_payment(Some(index))?;
    let mut w = read_encrypted()?;
    if !w.accounts().iter().any(|a| a.index == index) {
        return Err(ts!(
            "이 지갑에 없는 계정입니다",
            "That account doesn't exist in this wallet"
        )
        .into());
    }
    if w.active != index {
        w.active = index;
        write_encrypted(&w)?;
    }
    drop(_g);
    Ok(status_of(&w))
}

/// 계정 라벨의 앞뒤 공백·제어 문자를 제거하고 최대 길이로 자른다.
pub(super) fn clean_label(label: &str) -> String {
    label
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(LABEL_MAX_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// 계정 라벨을 변경한다(빈 값은 기본 표시명 사용).
#[tauri::command]
pub(crate) fn rename_account(index: u32, label: String) -> Result<WalletStatus, String> {
    let _permit = crate::finance::wallet_mutation()?;
    let _g = wallet_guard();
    let mut w = read_encrypted()?;
    let mut accounts = w.accounts();
    let Some(a) = accounts.iter_mut().find(|a| a.index == index) else {
        return Err(ts!(
            "이 지갑에 없는 계정입니다",
            "That account doesn't exist in this wallet"
        )
        .into());
    };
    a.label = clean_label(&label);
    w.accounts = accounts;
    write_encrypted(&w)?;
    drop(_g);
    Ok(status_of(&w))
}
