// 금고 작업 미리보기 토큰 발급, 비밀번호 실행, 멱등 제출과 내역 마감.
// 미리보기에서 본 금고·소유자·수수료 상한과 실행 직전 다시 검증한 값이 다르면 서명하지 않는다.
use super::intent::{history_meta, NormalizedVaultIntent};
use super::prepare::{checked_vault_tx, sign_and_verify};
use super::storage::{self, VaultRecord};
use super::{
    ensure_target, sim_message, verified_accounts, VaultAction, VaultExecResult, VaultPreview,
    CHANGED,
};
use crate::chain::{active_chain, with_pinned_chain};
use crate::finance::{FinanceOp, FINANCE_GATE};
use crate::history::{finish_vault_pending, log_vault_attempt, log_vault_pending};
use crate::i18n::{tf, ts};
use crate::seal::gate::{checked_settings, VerifiedPolicy};
use crate::simulate::{rpc::Rpc, SimError};
use crate::transfer::fault::{classify_send_error, SendFault};
use crate::transfer::{humanize_chain_error, prepare::parse_fee_wei, ManualSendError, SendError};
use crate::wallet::{active_account, unlock_verified, with_pinned_account};
use alloy::consensus::TxEnvelope;
use alloy::network::TransactionResponse;
use alloy::primitives::{hex, Address, B256, U256};
#[cfg(not(test))]
use alloy::providers::Provider;
use rand::{rngs::OsRng, RngCore};
use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::time::timeout;
use zeroize::Zeroizing;

const PREVIEW_TTL: Duration = Duration::from_secs(30);
const MAX_PREVIEW_TOKENS: usize = 64;
/// raw tx 제출 단계 타임아웃(초과 시 전송 여부 불명).
const SEND_WAIT: Duration = Duration::from_secs(30);
/// 불명 시 tx 해시 조회 타임아웃.
const LOOKUP_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
struct VaultPreviewToken {
    chain_id: u64,
    account: u32,
    action_digest: B256,
    vault_address: Address,
    destination: Address,
    onchain_owner: Address,
    is_external_owner: bool,
    fee_ceiling_wei: U256,
    policy_epoch: u64,
    wallet_epoch: u64,
    issued_at: Instant,
    #[cfg(test)]
    dir: Option<std::path::PathBuf>,
}

type Tokens = VecDeque<(String, VaultPreviewToken)>;
static TOKENS: LazyLock<Mutex<Tokens>> = LazyLock::new(Default::default);

fn tokens() -> MutexGuard<'static, Tokens> {
    let mut entries = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    entries.retain(|(_, t)| now.saturating_duration_since(t.issued_at) <= PREVIEW_TTL);
    entries
}

fn issue(token: VaultPreviewToken) -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let id = hex::encode(bytes);
    let mut entries = tokens();
    while entries.len() >= MAX_PREVIEW_TOKENS {
        entries.pop_front();
    }
    entries.push_back((id.clone(), token));
    id
}

fn consume(id: &str) {
    tokens().retain(|(k, _)| k != id);
}

#[cfg(test)]
pub(crate) fn clear_preview_tokens_for_dir(dir: &std::path::Path) {
    tokens().retain(|(_, t)| t.dir.as_deref() != Some(dir));
}

struct Expect {
    chain_id: u64,
    account: u32,
    action_digest: B256,
    max_fee_wei: U256,
}

fn verify_vault_token(id: Option<&str>, expect: &Expect) -> Result<VaultPreviewToken, String> {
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

#[derive(PartialEq, Eq)]
struct Target {
    chain_id: u64,
    account: u32,
    from: Address,
    rpc: String,
    wallet_epoch: u64,
    policy_epoch: u64,
}

impl Target {
    fn read(chain_id: u64, account: u32) -> Result<Self, String> {
        let wallet_epoch = FINANCE_GATE.wallet_epoch();
        let policy_epoch = FINANCE_GATE.policy_epoch();
        let settings = checked_settings()?;
        let active = active_account()?;
        let chain = active_chain();
        if settings.chain_id != chain_id || active.index != account || chain.chain_id != chain_id {
            return Err(CHANGED.into());
        }
        Ok(Self {
            chain_id,
            account,
            from: active.address.parse().map_err(|_| CHANGED)?,
            rpc: crate::policy::pick_rpc(settings.rpc_url.trim(), false, chain.default_rpc),
            wallet_epoch,
            policy_epoch,
        })
    }
}

/// RPC 대기 전후로 대상이 같을 때만 실행용 토큰을 발급한다.
#[tauri::command]
pub(crate) async fn preview_vault_action(
    action: VaultAction,
    chain_id: u64,
    account: u32,
) -> Result<VaultPreview, String> {
    let chain = active_chain();
    let target = Target::read(chain_id, account)?;
    let intent = match NormalizedVaultIntent::parse(&action, chain) {
        Ok(intent) => intent,
        Err(e) => return Ok(VaultPreview::blocked(e, action.kind(), chain_id)),
    };
    let kind = intent.kind();
    let digest = chain.vault_factory.map(|f| intent.digest(chain, f));
    let accounts = verified_accounts()?;
    let result = checked_vault_tx(&target.rpc, chain, target.from, intent, &accounts).await;
    if target != Target::read(chain_id, account)? {
        return Err(CHANGED.into());
    }
    let checked = match (result, digest) {
        (Ok(checked), Some(digest)) => (checked, digest),
        (Err(e), _) => return Ok(VaultPreview::blocked(e, kind, chain_id)),
        (Ok(_), None) => return Err(CHANGED.into()),
    };
    let (checked, action_digest) = checked;
    let mut preview = checked.preview;
    preview.review_id = Some(issue(VaultPreviewToken {
        chain_id,
        account,
        action_digest,
        vault_address: checked.vault_address,
        destination: checked.destination,
        onchain_owner: checked.onchain_owner,
        is_external_owner: checked.is_external_owner,
        fee_ceiling_wei: checked.fee_ceiling,
        policy_epoch: target.policy_epoch,
        wallet_epoch: target.wallet_epoch,
        issued_at: Instant::now(),
        #[cfg(test)]
        dir: crate::store::test_dir::get(),
    }));
    Ok(preview)
}

fn not_recorded() -> String {
    ts!(
        "내역에 기록하지 못해 보내지 않았습니다. 아무것도 보내지 않았습니다 — 디스크 공간을 확인하십시오.",
        "Couldn't write to the history, so nothing was sent. Check your disk space."
    )
    .into()
}

fn unknown_message(hash: &str, why: &str) -> String {
    tf!(
        "금고 거래가 체인에 들어갔는지 확인하지 못했습니다({why}). tx {hash} — 나갔을 수 있으니 **다시 보내기 전에** 익스플로러나 내역에서 먼저 확인하십시오.",
        "Couldn't confirm whether the vault transaction reached the chain ({why}). tx {hash} — it may have gone through, so check the explorer or history **before sending again**."
    )
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn execute_vault_action(
    password: String,
    action: VaultAction,
    chain_id: u64,
    account: u32,
    review_id: Option<String>,
    max_fee_wei: Option<String>,
    external_owner_confirmed: Option<bool>,
) -> Result<VaultExecResult, ManualSendError> {
    let password = Zeroizing::new(password);
    let permit = FINANCE_GATE
        .try_enter(FinanceOp::Vault)
        .map_err(|e| e.user_message())?;
    let settings = checked_settings()?;
    ensure_target(settings.chain_id, chain_id, Some(account))?;
    let chain = active_chain();
    let bound_fee = parse_fee_wei(max_fee_wei.as_deref())?;
    let intent = NormalizedVaultIntent::parse(&action, chain).map_err(sim_message)?;
    let factory = chain
        .vault_factory
        .ok_or_else(|| sim_message(SimError::failed("VAULT_UNAVAILABLE")))?;
    let token = verify_vault_token(
        review_id.as_deref(),
        &Expect {
            chain_id,
            account,
            action_digest: intent.digest(chain, factory),
            max_fee_wei: bound_fee,
        },
    )?;
    let is_deposit = matches!(intent, NormalizedVaultIntent::Deposit { .. });
    if token.is_external_owner && is_deposit && external_owner_confirmed != Some(true) {
        return Err("EXTERNAL_OWNER_CONFIRMATION_REQUIRED".to_string().into());
    }
    let (tag, kind) = (intent.history_tag(), intent.kind());
    let is_create = matches!(intent, NormalizedVaultIntent::CreateVault { .. });
    with_pinned_chain(
        chain_id,
        with_pinned_account(account, async {
            let keys = unlock_verified(&password).inspect_err(|e| {
                let m = history_meta(&intent, chain, token.destination);
                let v = token.vault_address.to_string();
                log_vault_attempt(&m.token, &m.to, &m.amount, "failed", e, tag, &v)
            })?;
            drop(password);
            let policy = VerifiedPolicy::for_payment(&keys)?;
            policy.validate_payment(&permit, None)?;
            let accounts = verified_accounts()?;
            let from = keys.payment.address();
            let checked = Box::pin(checked_vault_tx(&policy.rpc_url, chain, from, intent, &accounts))
                .await
                .map_err(sim_message)?;
            if checked.fee_ceiling > bound_fee
                || checked.vault_address != token.vault_address
                || checked.destination != token.destination
                || checked.onchain_owner != token.onchain_owner
                || checked.is_external_owner != token.is_external_owner
            {
                return Err(CHANGED.to_string().into());
            }
            policy.validate_payment(&permit, None)?;
            let (meta, vault) = (checked.history.clone(), checked.vault_address);
            let vault_str = vault.to_string();
            let (provider, rpc_url, policy_epoch, envelope, raw) =
                sign_and_verify(&keys.payment, checked)
                    .await
                    .map_err(sim_message)?;
            let tx_hash = *envelope.tx_hash();
            let hash = tx_hash.to_string();
            let finish = |id: &str, status: &str, detail: &str| {
                finish_vault_pending(id, &meta.token, &meta.to, &meta.amount, status, detail, tag, &vault_str)
            };
            // 제출 직전 tx 해시를 선기록한다. 기록 실패 시 크래시 유실을 막기 위해 제출하지 않는다.
            let id = match log_vault_pending(&from.to_string(), &meta.token, &meta.to, &meta.amount, &hash, tag, &vault_str) {
                Ok(id) => id,
                Err(written) => {
                    if let Some(id) = written {
                        finish(&id, "failed", "VAULT_TX_FAILED");
                    }
                    return Err(not_recorded().into());
                }
            };
            if let Err(e) = policy.validate_payment(&permit, None) {
                finish(&id, "failed", "VAULT_TX_FAILED");
                return Err(e.into());
            }
            let validate = || policy.validate_payment(&permit, None);
            match submit(provider, &rpc_url, policy_epoch, &envelope, &raw, &meta.token, validate)
                .await
            {
                Ok(hash) => {
                    finish(&id, "sent", &hash);
                    if let Some(review) = review_id.as_deref() {
                        consume(review);
                    }
                    let record =
                        VaultRecord::new_pending(vault, factory, crate::store::now_secs(), tx_hash);
                    let saved = is_create
                        && storage::save_if_empty(&policy.owner, chain_id, record).unwrap_or(false);
                    Ok(VaultExecResult {
                        tx_hash: hash,
                        vault_address: vault_str,
                        action_kind: kind,
                        saved,
                    })
                }
                Err(SendError::Failed(msg)) => {
                    finish(&id, "failed", "VAULT_TX_FAILED");
                    Err(SendError::Failed(msg).into())
                }
                Err(SendError::Unknown { hash, msg }) => {
                    finish(&id, "unknown", &hash);
                    if let Some(review) = review_id.as_deref() {
                        consume(review);
                    }
                    if is_create {
                        let rec = VaultRecord::new_pending(vault, factory, crate::store::now_secs(), tx_hash);
                        let _ = storage::save_if_empty(&policy.owner, chain_id, rec);
                    }
                    #[cfg(not(test))]
                    crate::notify::show_notification(
                        ts!("금고 거래 확인 필요", "Vault transaction needs checking"),
                        ts!(
                            "금고 거래가 체인에 들어갔는지 확인하지 못했습니다. 다시 보내기 전에 내역을 먼저 확인하십시오.",
                            "A vault transaction's arrival on-chain couldn't be confirmed. Check the history before sending again."
                        ),
                    );
                    Err(SendError::Unknown { hash, msg }.into())
                }
            }
        }),
    )
    .await
}

/// 이미 서명한 바이트만 다시 제출한다. 명시적 거절만 미전송으로 확정하고 나머지는 불명으로 남긴다.
async fn submit(
    mut provider: Rpc,
    url: &str,
    policy_epoch: u64,
    envelope: &TxEnvelope,
    raw: &[u8],
    token: &str,
    validate: impl Fn() -> Result<(), String>,
) -> Result<String, SendError> {
    let expected = *envelope.tx_hash();
    let hash = expected.to_string();
    let unknown = |why: &str| SendError::Unknown {
        msg: unknown_message(&hash, why),
        hash: hash.clone(),
    };
    let send = |p: &Rpc| {
        let p = p.clone();
        async move {
            let reply = p.send_raw_transaction(raw).await?;
            #[cfg(not(test))]
            let reply = *reply.tx_hash();
            Ok::<_, alloy::providers::transport::TransportError>(reply)
        }
    };
    match timeout(SEND_WAIT, send(&provider)).await {
        Ok(Ok(received)) if received == expected => return Ok(hash),
        Ok(Ok(_)) => return Err(unknown("HASH_MISMATCH")),
        Ok(Err(e)) if classify_send_error(&e) == SendFault::Rejected => {
            return Err(SendError::Failed(humanize_chain_error(&e.to_string(), token)));
        }
        Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
            crate::simulate::rpc::reset_submit_provider(&mut provider, url, policy_epoch);
        }
        Err(_) => crate::simulate::rpc::reset_submit_provider(&mut provider, url, policy_epoch),
        Ok(Err(_)) => {}
    }
    if validate().is_err() {
        return Err(unknown("SUBMISSION_UNKNOWN"));
    }
    match timeout(LOOKUP_WAIT, provider.get_transaction_by_hash(expected)).await {
        Ok(Ok(Some(tx))) if tx.tx_hash() == expected => return Ok(hash),
        Ok(Ok(Some(_))) => return Err(unknown("HASH_MISMATCH")),
        Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
            crate::simulate::rpc::reset_submit_provider(&mut provider, url, policy_epoch);
        }
        Err(_) => crate::simulate::rpc::reset_submit_provider(&mut provider, url, policy_epoch),
        _ => {}
    }
    if validate().is_ok() {
        match timeout(SEND_WAIT, send(&provider)).await {
            Ok(Ok(received)) if received == expected => return Ok(hash),
            Ok(Err(e)) if crate::rpc_pool::is_fatal_transport_error(&e) => {
                crate::rpc_pool::invalidate_url(url, policy_epoch);
            }
            Err(_) => crate::rpc_pool::invalidate_url(url, policy_epoch),
            _ => {}
        }
    }
    Err(unknown("SUBMISSION_UNKNOWN"))
}
