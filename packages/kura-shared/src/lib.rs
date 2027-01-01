// 로컬 데이터 폴더(`~/.kura`, 기존 `~/.jigap` 호환) 파일 해석과 공용 규칙의 단일 정본.
// GUI(src-tauri)와 MCP·CLI(kura-mcp)가 동일한 크레이트를 의존해
// 체인·RPC·계정·거래 내역·승인 시도 기록을 같은 규칙으로 해석한다.

pub mod agent;
pub mod approval;
pub mod catalog;
pub mod custom_services;
mod custom_services_url;
pub mod erc8021;
pub mod export;
pub mod fsutil;
pub mod guard;
mod history;
pub mod owner;
pub mod payment_slot;
pub mod saving;
mod settings;
pub mod statement;
mod syslang;
pub mod taint;
pub mod verify_link;
pub mod worker;

pub use agent::{
    agent_id_ok, agent_key_path, agents_hash_preimage, is_custom_agent_id, is_official_agent_id,
    mandate_signing_bytes, normalize_seller, project_ok, receipt_signing_bytes, request_message,
    AgentKeyFile, AgentSig, AgentsFile, MandateBody, ReceiptBody, RegisteredAgent, RequestFields,
    SignedNote, AGENTS_DIR, AGENTS_FILE, AGENTS_FILE_MAX_BYTES, AGENTS_FILE_VERSION, AGENT_ENV,
    AGENT_IDS, AGENT_KEY_MAX_BYTES, AGENT_KEY_VERSION, CUSTOM_AGENT_PREFIX, MANDATE_KIND,
    MANDATE_MAX_DAYS, MANDATE_MAX_SELLERS, MAX_REGISTERED_AGENTS, PROJECT_MAX_CHARS, RECEIPT_KIND,
    WORKER_AGENT_ID,
};
pub use approval::{
    after_timeout, attempt_allows_retry, attempt_id_ok, attempt_path, attempt_prunable,
    attempt_status_for_wait, kinds_legacy, kinds_supported, lease_lapsed,
    read_attempt_result_at as read_attempt_at, remove_request_if_mine, result_file_path,
    AfterTimeout, AttemptRead, AttemptRecord, AttemptStatus, RemoveOutcome, APPROVALS_DIR,
    APPROVAL_KEEP_SECS, ATTEMPT_DONE, ATTEMPT_FAILED, ATTEMPT_HANDED, ATTEMPT_SENDING,
    ATTEMPT_UNKNOWN, ATTEMPT_VERSION, KIND_TRANSFER, KIND_X402, LEASE_TOUCH_SECS,
    REQUEST_LEASE_SECS,
};
pub use catalog::{
    catalog_services, collect_service_categories, filter_catalog_services, filter_service_entries,
    ServiceEntry, CATALOG_CATEGORIES, CATALOG_VERIFIED_AT,
};
pub use custom_services::{
    all_services_in, append_custom_service, custom_service_id_ok, custom_services_path,
    read_custom_services_in, validate_public_https_url, validate_stored_custom_services,
    CustomServiceInput, CustomServiceRecord, CUSTOM_SERVICES_FILE, CUSTOM_SERVICES_MAX_BYTES,
    CUSTOM_SERVICE_PREFIX, MAX_CUSTOM_SERVICES,
};
pub use erc8021::{
    append_kura_suffix, decode_schema0_suffix, encode_schema0, is_valid_code, kura_data_suffix,
    strip_kura_suffix, DecodedSuffix, Erc8021Error, ERC8021_DELIMITER, ERC8021_MARKER,
    ERC8021_MAX_CODES_BYTES, ERC8021_SCHEMA_0, KURA_BUILDER_CODE, KURA_DATA_SUFFIX,
    KURA_DATA_SUFFIX_LEN,
};
pub use fsutil::rename_atomic;
#[cfg(windows)]
pub use syslang::windows_ui_is_korean;
pub use guard::{
    has_unsafe_control_chars, host_is_idn_or_punycode, is_valid_evm_address,
    normalize_evm_address, normalize_origin_parts, normalize_target_parts, origin_host,
    origin_is_idn, sanitize_display_label, TrustedSeller, MAX_TRUSTED_SELLERS, RAPID_MAX,
    REPEAT_WINDOW_SECS, SIMILAR_MAX_MATCHES, SIMILAR_MAX_TYPO_DIFF, SIMILAR_MIN_EDGE, SIMILAR_VANITY_EDGE,
    TAINT_FUTURE_TOLERANCE_SECS, TAINT_MAX_ENTRIES, TAINT_MAX_ITEMS_PER_ENTRY,
    TAINT_MAX_SCAN_BYTES, TAINT_MAX_STR_CHARS, TAINT_TTL_SECS,
};
pub use history::{
    deposit_as_history, deposits_of, history_archive_path, history_owned_by,
    history_strictly_owned_by, is_active_payment_status, is_vault_inflow_action, merge_received,
    read_deposit_log,
    read_history_archive, read_sent_history, redact_urls, Deposit, DepositLog, HistoryEntry,
    HISTORY_HOT_CAP,
};
pub use owner::{wallet_accounts_sign_message, WalletOwner};
pub use payment_slot::{PaymentSlot, SlotError};
pub use saving::{
    savings_file_name, seller_payments_within, seller_rate_exceeded, SavingEntry, CACHE_DIR,
    CACHE_ENTRY_MAX_BYTES, CACHE_MAX_ENTRIES, CACHE_MAX_TTL_SECS, CACHE_TOTAL_MAX_BYTES,
    SAVINGS_KEEP_SECS, SAVINGS_MAX_BYTES, SELLER_PER_MIN, SELLER_WINDOW_SECS,
};
pub use settings::{
    account_file_name, agent_lookup_for, agent_lookup_in, chain_file_name, chain_id_for,
    chain_id_in, data_dir_in, data_dir_label, is_legacy_arc_chain, normalize_accounts,
    path_present, pick_active, pick_rpc, rpc_url_for, rpc_url_in, wallet_exists_in, Account,
    SettingsFile, BASE_MAINNET_ID, BASE_SEPOLIA_ID, DATA_DIR_NAME, LEGACY_DIR_NAME,
    SUPPORTED_CHAIN_IDS,
};
pub use taint::{
    parse_tainted_from, prune_taint_store, taint_key_ok, taint_store_paths, ResponseTaint,
    TaintEvidence, TaintReason, TaintStoreFile, CAPABILITY_HEADLESS_AUTO_V1, CAPABILITY_TAINT_V1,
    TAINT_DIR_NAME, TAINT_STORE_VERSION, TAINT_UNATTRIBUTED_KEY,
};
pub use verify_link::{base64url_encode, build_verify_link, VERIFY_PAGE_URL};

#[cfg(test)]
mod agent_tests;
#[cfg(test)]
mod catalog_tests;
#[cfg(test)]
mod custom_services_tests;
#[cfg(test)]
mod erc8021_tests;
#[cfg(test)]
mod export_tests;
#[cfg(test)]
mod guard_tests;
#[cfg(test)]
mod tests;
