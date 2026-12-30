// 읽기 전용 지갑 상태·잔액·거래 내역 조회.
// 비밀(니모닉·개인키)은 다루지 않고 공개 메타데이터와 RPC 잔액만 읽는다.
// 활성 체인과 RPC 해석 규칙은 `kura-shared` 크레이트를 GUI와 공유한다.

use crate::{tf, ts};
use alloy::primitives::{
    utils::{format_ether, format_units},
    Address, U256,
};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::sol;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::chain::{active_chain, chain_file};
use crate::policy::{self, SettingsFile};

mod accounts;
mod seal;
#[cfg(test)]
pub(crate) mod tests;

sol! {
    #[sol(rpc)]
    interface IERC20 {
        function balanceOf(address owner) external view returns (uint256);
    }
}

pub fn data_dir() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(home) = std::env::var_os("KURA_TEST_HOME") {
        if !home.is_empty() {
            return Ok(policy::data_dir_in(Path::new(&home)));
        }
    }
    let home = dirs::home_dir().ok_or(ts!(
        "홈 디렉터리를 찾지 못했습니다.",
        "Couldn't find the home folder"
    ))?;
    Ok(policy::data_dir_in(&home))
}

/// 계정별 데이터 파일 이름(GUI와 `kura-shared` 공유).
pub use crate::policy::account_file_name;

fn settings_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("settings.json"))
}

/// 지정 체인 스냅샷에 맞는 RPC URL을 결정한다(`policy::rpc_url_for` + `policy::pick_rpc`).
/// settings.json의 체인이 `chain`과 다르면 커스텀 RPC를 무시하고 공식 RPC를 사용한다.
pub fn effective_rpc_for(chain: crate::chain::ChainConfig) -> String {
    let file = settings_path()
        .map(|p| SettingsFile::read(&p))
        .unwrap_or(SettingsFile::Unreadable);
    policy::pick_rpc(
        &policy::rpc_url_for(&file),
        crate::chain::rpc_differs_from_chain(chain.chain_id),
        chain.default_rpc,
    )
}

pub fn effective_rpc() -> String {
    effective_rpc_for(active_chain())
}

/// 문자열 내 URL을 `[RPC]`로 마스킹한다(GUI와 `policy::redact_urls` 공유).
pub use crate::policy::redact_urls;

/// HD 파생 계정 공개 정보(GUI와 `policy::Account` 공유).
pub use crate::policy::Account;

/// 지갑 상태와 활성 계정·네트워크 정보(`state`: `"encrypted"` | `"legacy"` | `"none"`).
#[derive(Serialize)]
pub struct WalletStatus {
    pub state: String,
    /// 활성 계정 주소(잔액·내역·결제 요청 기준).
    pub address: Option<String>,
    pub backed_up: bool,
    /// 활성 계정 파생 인덱스.
    pub account: u32,
    /// 전체 계정 목록(인덱스 순, `encrypted`가 아니면 비어 있음).
    pub accounts: Vec<Account>,
    /// 활성 Base 체인 ID(`8453` 또는 `84532`).
    pub chain_id: u64,
    /// 활성 네트워크 이름(`"base"` 또는 `"base-sepolia"`).
    pub network: &'static str,
    /// 지원 종료된 Arc 설정에서 Base Sepolia로 폴백 중인지 여부.
    pub legacy_arc_fallback: bool,
}

/// `wallet.enc`의 공개 메타데이터 뷰(암호문·솔트 등 비밀 필드는 역직렬화하지 않음).
#[derive(Deserialize)]
struct EncMeta {
    #[serde(default)]
    version: u8,
    wallet_id: Option<String>,
    accounts_sig: Option<String>,
    address: String,
    #[serde(default)]
    backed_up: bool,
    /// 계정 목록(구버전 파일에 없으면 계정 0 단일 목록으로 정규화).
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    active: u32,
}

/// 공개 API에는 검증을 마친 목록과 그 목록에서 고른 활성 계정만 전달한다.
struct VerifiedMeta {
    backed_up: bool,
    accounts: Vec<Account>,
    active: Account,
}

fn read_enc_meta(path: &Path) -> Result<VerifiedMeta, String> {
    let data = fs::read_to_string(path).map_err(|e| {
        tf!(
            "지갑 파일을 읽지 못했습니다: {e}",
            "Couldn't read the wallet file: {e}"
        )
    })?;
    let meta: EncMeta = serde_json::from_str(&data).map_err(|e| {
        tf!(
            "지갑 파일을 해석하지 못했습니다: {e}",
            "Couldn't parse the wallet file: {e}"
        )
    })?;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    seal::verify_for_wallet(dir, &meta.address, meta.wallet_id.as_deref(), meta.version)?;
    let (accounts, active) = meta.verified_accounts()?;
    Ok(VerifiedMeta {
        active,
        accounts,
        backed_up: meta.backed_up,
    })
}

fn active_account_in(dir: &Path) -> Result<Account, String> {
    Ok(read_enc_meta(&dir.join("wallet.enc"))?.active)
}

/// 현재 활성 계정을 반환한다(암호화 지갑이 없으면 에러).
pub fn active_account() -> Result<Account, String> {
    active_account_in(&data_dir()?)
}

#[derive(Deserialize)]
struct LegacyMeta {
    address: String,
}

pub(crate) fn wallet_status_in(dir: &Path) -> Result<WalletStatus, String> {
    let (chain, legacy_arc_fallback) = crate::chain::active_chain_state_in(dir);
    let chain_id = chain.chain_id;
    let network = chain.x402_network_v1;
    let enc = dir.join("wallet.enc");
    if policy::path_present(&enc) {
        let m = read_enc_meta(&enc)?;
        return Ok(WalletStatus {
            state: "encrypted".into(),
            address: Some(m.active.address),
            backed_up: m.backed_up,
            account: m.active.index,
            accounts: m.accounts,
            chain_id,
            network,
            legacy_arc_fallback,
        });
    }
    let legacy = dir.join("wallet.json");
    if policy::path_present(&legacy) {
        seal::ensure_absent(dir)?;
        let data = fs::read_to_string(&legacy).map_err(|e| {
            tf!(
                "지갑 파일을 읽지 못했습니다: {e}",
                "Couldn't read the wallet file: {e}"
            )
        })?;
        let m: LegacyMeta = serde_json::from_str(&data).map_err(|e| {
            tf!(
                "지갑 파일을 해석하지 못했습니다: {e}",
                "Couldn't parse the wallet file: {e}"
            )
        })?;
        return Ok(WalletStatus {
            state: "legacy".into(),
            address: Some(m.address),
            backed_up: false,
            account: 0,
            accounts: Vec::new(),
            chain_id,
            network,
            legacy_arc_fallback,
        });
    }
    Ok(WalletStatus {
        state: "none".into(),
        address: None,
        backed_up: false,
        account: 0,
        accounts: Vec::new(),
        chain_id,
        network,
        legacy_arc_fallback,
    })
}

/// 지갑 파일 상태를 반환한다(비밀번호 불필요).
pub fn wallet_status() -> Result<WalletStatus, String> {
    wallet_status_in(&data_dir()?)
}

/// 네이티브 ETH(가스)와 USDC(결제) 잔액(십진수 문자열).
#[derive(Serialize)]
pub struct Balances {
    pub eth: String,
    pub usdc: String,
}

/// RPC의 실제 체인 ID가 대상 체인과 일치하는지 검증한다.
fn rpc_chain_matches(got: u64, want: u64) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    Err(tf!(
        "지정한 RPC 가 다른 체인(id {got})에 붙어 있습니다 — 고른 네트워크(id {want})와 달라 잔액을 표시하지 않습니다. 설정에서 RPC 를 비우거나 맞는 주소로 바꾸십시오.",
        "The custom RPC is on a different chain (id {got}) than the network you picked (id {want}), so the balance isn't shown. Clear the RPC in Settings or point it at the right chain."
    ))
}

/// 활성 체인에서 네이티브 ETH와 USDC 잔액을 조회한다.
pub async fn get_balances(addr_hex: &str) -> Result<Balances, String> {
    get_balances_on(addr_hex, active_chain()).await
}

/// 지정 체인 스냅샷에서 네이티브 ETH와 USDC 잔액을 조회한다.
pub async fn get_balances_on(
    addr_hex: &str,
    chain: crate::chain::ChainConfig,
) -> Result<Balances, String> {
    let addr: Address = addr_hex
        .parse()
        .map_err(|e| tf!("주소를 해석하지 못했습니다: {e}", "Couldn't read that address: {e}"))?;

    let provider = ProviderBuilder::new()
        .connect(&effective_rpc_for(chain))
        .await
        .map_err(|e| {
            tf!(
                "RPC 서버에 연결하지 못했습니다: {}",
                "Couldn't reach the RPC server: {}",
                redact_urls(&e.to_string())
            )
        })?;

    let usdc_contract = IERC20::new(chain.usdc_address, &provider);
    // 지정 RPC의 체인 ID가 대상 체인과 다르면 잔액을 반환하지 않는다.
    let want = chain.chain_id;
    let (_, wei, raw): ((), U256, U256) = tokio::try_join!(
        async {
            let got = provider.get_chain_id().await.map_err(|e| {
                tf!(
                    "RPC의 체인을 확인하지 못했습니다: {}",
                    "Couldn't check the RPC's chain: {}",
                    redact_urls(&e.to_string())
                )
            })?;
            rpc_chain_matches(got, want)
        },
        async {
            provider.get_balance(addr).await.map_err(|e| {
                tf!(
                    "ETH 잔액을 불러오지 못했습니다: {}",
                    "Couldn't read the ETH balance: {}",
                    redact_urls(&e.to_string())
                )
            })
        },
        async {
            usdc_contract.balanceOf(addr).call().await.map_err(|e| {
                tf!(
                    "USDC 잔액을 불러오지 못했습니다: {}",
                    "Couldn't read the USDC balance: {}",
                    redact_urls(&e.to_string())
                )
            })
        },
    )?;

    Ok(Balances {
        eth: format_ether(wei),
        usdc: format_units(raw, chain.usdc_decimals).map_err(|e| {
            tf!(
                "USDC 단위를 변환하지 못했습니다: {e}",
                "Couldn't convert the USDC amount: {e}"
            )
        })?,
    })
}

/// 거래 내역 항목(GUI와 `policy::HistoryEntry` 공유).
pub use crate::policy::HistoryEntry;

/// 활성 계정의 최근 거래 내역을 최신순으로 최대 `limit`건 읽는다(보낸 기록 + 입금 기록 병합).
/// 활성 계정(암호화 지갑 또는 구 평문 지갑)을 확정하지 못하면 빈 소유자 폴백 없이 오류를 반환한다.
pub fn read_history(limit: usize) -> Result<Vec<HistoryEntry>, String> {
    let dir = data_dir()?;
    read_history_in(&dir, chain_file, limit)
}

/// 지정 디렉터리에서 거래 내역 소유 계정을 한 번만 확정한다(암호화 지갑 우선, 구 평문 지갑 폴백).
fn active_history_account_in(dir: &Path) -> Result<Account, String> {
    let enc = dir.join("wallet.enc");
    let acc = if policy::path_present(&enc) {
        read_enc_meta(&enc)?.active
    } else {
        let legacy = dir.join("wallet.json");
        if !policy::path_present(&legacy) {
            return Err(ts!("지갑이 아직 설정되지 않았습니다.", "No wallet is set up yet").into());
        }
        seal::ensure_absent(dir)?;
        let data = fs::read_to_string(&legacy).map_err(|e| {
            tf!(
                "지갑 파일을 읽지 못했습니다: {e}",
                "Couldn't read the wallet file: {e}"
            )
        })?;
        let m: LegacyMeta = serde_json::from_str(&data).map_err(|e| {
            tf!(
                "지갑 파일을 해석하지 못했습니다: {e}",
                "Couldn't parse the wallet file: {e}"
            )
        })?;
        Account {
            index: 0,
            address: m.address,
            label: String::new(),
        }
    };
    if acc.address.trim().is_empty() {
        return Err(ts!(
            "현재 계정 주소를 확인하지 못했습니다.",
            "Couldn't determine the active account address"
        )
        .into());
    }
    Ok(acc)
}

fn read_history_in(
    dir: &Path,
    chain_file_fn: impl Fn(&str) -> String,
    limit: usize,
) -> Result<Vec<HistoryEntry>, String> {
    let acc = active_history_account_in(dir)?;
    let owner = acc.address.trim();
    let hist_path = dir.join(account_file_name(&chain_file_fn("history"), acc.index));
    let mut entries = crate::policy::read_sent_history(&hist_path, limit, owner);
    for e in &mut entries {
        e.detail = redact_urls(&e.detail);
    }
    let dep_path = dir.join(account_file_name(&chain_file_fn("deposits"), acc.index));
    let deposits = crate::policy::deposits_of(&dep_path, owner);
    let mut list = crate::policy::merge_received(entries, &deposits);
    list.truncate(limit);
    Ok(list)
}
