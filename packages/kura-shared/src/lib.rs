// ~/.jigap 파일 해석과 공용 규칙의 단일 정본.
// GUI(src-tauri)와 MCP·CLI(kura-mcp)가 동일한 크레이트를 의존해
// 체인·RPC·계정·거래 내역·승인 시도 기록을 같은 규칙으로 해석한다.

pub mod approval;
mod history;
pub mod owner;
pub mod payment_slot;
mod settings;

pub use approval::{
    after_timeout, attempt_allows_retry, attempt_id_ok, attempt_path, attempt_prunable,
    attempt_status_for_wait, kinds_legacy, kinds_supported, lease_lapsed,
    read_attempt_result_at as read_attempt_at, remove_request_if_mine, result_file_path,
    AfterTimeout, AttemptRead, AttemptRecord, AttemptStatus, RemoveOutcome, APPROVALS_DIR,
    APPROVAL_KEEP_SECS, ATTEMPT_DONE, ATTEMPT_FAILED, ATTEMPT_HANDED, ATTEMPT_SENDING,
    ATTEMPT_UNKNOWN, ATTEMPT_VERSION, KIND_TRANSFER, KIND_X402, LEASE_TOUCH_SECS,
    REQUEST_LEASE_SECS,
};
pub use history::{
    deposit_as_history, deposits_of, history_archive_path, history_owned_by, merge_received,
    read_deposit_log, read_history_archive, read_sent_history, redact_urls, Deposit, DepositLog,
    HistoryEntry, HISTORY_HOT_CAP,
};
pub use owner::WalletOwner;
pub use payment_slot::{PaymentSlot, SlotError};
pub use settings::{
    account_file_name, agent_lookup_for, agent_lookup_in, chain_file_name, chain_id_for,
    chain_id_in, is_legacy_arc_chain, jigap_dir_in, normalize_accounts, pick_active, pick_rpc,
    rpc_url_for, rpc_url_in, wallet_exists_in, Account, SettingsFile, BASE_MAINNET_ID,
    BASE_SEPOLIA_ID, JIGAP_DIR_NAME, SUPPORTED_CHAIN_IDS,
};

#[cfg(test)]
mod tests;
