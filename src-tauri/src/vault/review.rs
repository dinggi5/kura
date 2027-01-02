// 금고 미리보기 토큰 저장소와 긴급 회수 유사 주소 검증.
// 미리보기에서 확인한 금고·수취 주소·수수료 상한·유사 주소 검토 ID를 서명 직전까지 고정한다.
use super::CHANGED;
use crate::finance::FINANCE_GATE;
use crate::history::corpus::GuardScope;
use crate::similar;
use alloy::primitives::{Address, B256, U256};
use rand::{rngs::OsRng, RngCore};
use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const PREVIEW_TTL: Duration = Duration::from_secs(30);
const MAX_PREVIEW_TOKENS: usize = 64;

#[derive(Clone, Debug)]
pub(super) struct VaultPreviewToken {
    pub(super) chain_id: u64,
    pub(super) account: u32,
    pub(super) action_digest: B256,
    pub(super) vault_address: Address,
    pub(super) destination: Address,
    pub(super) onchain_owner: Address,
    pub(super) is_external_owner: bool,
    pub(super) address_review_id: Option<String>,
    pub(super) fee_ceiling_wei: U256,
    pub(super) policy_epoch: u64,
    pub(super) wallet_epoch: u64,
    pub(super) issued_at: Instant,
    #[cfg(test)]
    pub(super) dir: Option<std::path::PathBuf>,
}

type Tokens = VecDeque<(String, VaultPreviewToken)>;
static TOKENS: LazyLock<Mutex<Tokens>> = LazyLock::new(Default::default);

fn tokens() -> MutexGuard<'static, Tokens> {
    let mut entries = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    entries.retain(|(_, t)| now.saturating_duration_since(t.issued_at) <= PREVIEW_TTL);
    entries
}

pub(super) fn issue(token: VaultPreviewToken) -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let id = alloy::primitives::hex::encode(bytes);
    let mut entries = tokens();
    while entries.len() >= MAX_PREVIEW_TOKENS {
        entries.pop_front();
    }
    entries.push_back((id.clone(), token));
    id
}

pub(super) fn consume(id: &str) {
    tokens().retain(|(k, _)| k != id);
}

#[cfg(test)]
pub(crate) fn clear_preview_tokens_for_dir(dir: &std::path::Path) {
    tokens().retain(|(_, t)| t.dir.as_deref() != Some(dir));
}

pub(super) struct Expect {
    pub(super) chain_id: u64,
    pub(super) account: u32,
    pub(super) action_digest: B256,
    pub(super) max_fee_wei: U256,
}

pub(super) fn verify_vault_token(
    id: Option<&str>,
    expect: &Expect,
) -> Result<VaultPreviewToken, String> {
    let id = id.ok_or(CHANGED)?;
    let entries = tokens();
    let (_, tok) = entries.iter().find(|(k, _)| k == id).ok_or(CHANGED)?;
    if tok.chain_id != expect.chain_id
        || tok.account != expect.account
        || tok.action_digest != expect.action_digest
        || tok.fee_ceiling_wei != expect.max_fee_wei
        || tok.policy_epoch != FINANCE_GATE.policy_epoch()
        || tok.wallet_epoch != FINANCE_GATE.wallet_epoch()
    {
        return Err(CHANGED.into());
    }
    Ok(tok.clone())
}

/// 소유자가 아닌 주소로 긴급 회수할 때 유사 주소 검토 ID를 계산한다.
pub(super) fn withdraw_address_review(
    chain_id: u64,
    account: u32,
    destination: Address,
    onchain_owner: Address,
) -> Result<Option<String>, String> {
    if destination == onchain_owner {
        return Ok(None);
    }
    let scope = GuardScope::active()?;
    if scope.chain_id != chain_id || scope.account != account {
        return Err(CHANGED.into());
    }
    let check = similar::check_for_scope(&destination.to_string(), &scope)?;
    Ok(Some(check.review_id))
}

/// 실행 직전 유사 주소 코퍼스를 다시 대조하고, 경고가 있으면 사용자 확인을 강제한다.
pub(super) fn verify_withdraw_address(
    chain_id: u64,
    account: u32,
    token: &VaultPreviewToken,
    address_confirmed: Option<bool>,
) -> Result<(), String> {
    if token.destination == token.onchain_owner {
        return Ok(());
    }
    let scope = GuardScope::active()?;
    if scope.chain_id != chain_id || scope.account != account {
        return Err(CHANGED.into());
    }
    let check = similar::check_for_scope(&token.destination.to_string(), &scope)?;
    if token.address_review_id.as_deref() != Some(check.review_id.as_str()) {
        return Err(CHANGED.into());
    }
    if (!check.matches.is_empty() || check.unreadable) && address_confirmed != Some(true) {
        return Err("ADDRESS_CONFIRMATION_REQUIRED".into());
    }
    Ok(())
}
