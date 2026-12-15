// 읽기 전용 지갑 상태·잔액·거래 내역 조회.
// 비밀(니모닉·개인키)은 다루지 않고 공개 메타데이터와 RPC 잔액만 읽는다.
// 활성 체인과 RPC 해석 규칙은 `shared/policy.rs`를 GUI와 공유한다.

use crate::{tf, ts};
use alloy::primitives::{
    utils::{format_ether, format_units},
    Address, U256,
};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::sol;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::chain::{active_chain, chain_file};
use crate::policy::{self, SettingsFile};

sol! {
    #[sol(rpc)]
    interface IERC20 {
        function balanceOf(address owner) external view returns (uint256);
    }
}

pub fn jigap_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or(ts!(
        "홈 디렉터리를 찾을 수 없습니다",
        "Couldn't find the home folder"
    ))?;
    Ok(policy::jigap_dir_in(&home))
}

fn enc_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.enc"))
}

fn legacy_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("wallet.json"))
}

/// 활성 계정의 내역 파일 경로(체인별 + 계정별).
/// `wallet.enc`가 없을 때만(평문 지갑) 계정 0으로 폴백하고, 파일이 손상·읽기 실패이면 에러를 반환해
/// 다른 계정의 내역이 노출되는 것을 막는다.
fn history_path() -> Result<PathBuf, String> {
    let index = history_account_index(enc_path()?.exists(), active_account)?;
    Ok(jigap_dir()?.join(account_file_name(&chain_file("history"), index)))
}

/// 내역 파일의 계정 인덱스를 결정한다(`wallet.enc`가 없을 때만 0 폴백).
fn history_account_index(
    enc_exists: bool,
    active: impl FnOnce() -> Result<Account, String>,
) -> Result<u32, String> {
    if enc_exists {
        Ok(active()?.index)
    } else {
        Ok(0)
    }
}

/// 계정별 데이터 파일 이름(GUI와 `shared/policy.rs` 공유).
pub use crate::policy::account_file_name;

fn settings_path() -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join("settings.json"))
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
    address: String,
    #[serde(default)]
    backed_up: bool,
    /// 계정 목록(구버전 파일에 없으면 계정 0 단일 목록으로 정규화).
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    active: u32,
}

impl EncMeta {
    /// 계정 목록을 인덱스 순으로 정규화한다(`policy::normalize_accounts`).
    fn accounts(&self) -> Vec<Account> {
        crate::policy::normalize_accounts(&self.address, &self.accounts)
    }

    /// 활성 계정을 반환한다(없으면 계정 0 폴백, `policy::pick_active`).
    fn active_account(&self) -> Account {
        crate::policy::pick_active(&self.accounts(), self.active)
    }
}

fn read_enc_meta() -> Result<EncMeta, String> {
    let data = fs::read_to_string(enc_path()?).map_err(|e| {
        tf!(
            "지갑 파일 읽기 실패: {e}",
            "Couldn't read the wallet file: {e}"
        )
    })?;
    serde_json::from_str(&data).map_err(|e| {
        tf!(
            "지갑 파일 파싱 실패: {e}",
            "Couldn't parse the wallet file: {e}"
        )
    })
}

/// 현재 활성 계정을 반환한다(암호화 지갑이 없으면 에러).
pub fn active_account() -> Result<Account, String> {
    Ok(read_enc_meta()?.active_account())
}

#[derive(Deserialize)]
struct LegacyMeta {
    address: String,
}

/// 지갑 파일 상태를 반환한다(비밀번호 불필요).
pub fn wallet_status() -> Result<WalletStatus, String> {
    let (chain, legacy_arc_fallback) = crate::chain::active_chain_state();
    let chain_id = chain.chain_id;
    let network = chain.x402_network_v1;
    if enc_path()?.exists() {
        let m = read_enc_meta()?;
        let active = m.active_account();
        return Ok(WalletStatus {
            state: "encrypted".into(),
            address: Some(active.address),
            backed_up: m.backed_up,
            account: active.index,
            accounts: m.accounts(),
            chain_id,
            network,
            legacy_arc_fallback,
        });
    }
    if legacy_path()?.exists() {
        let data = fs::read_to_string(legacy_path()?).map_err(|e| {
            tf!(
                "지갑 파일 읽기 실패: {e}",
                "Couldn't read the wallet file: {e}"
            )
        })?;
        let m: LegacyMeta = serde_json::from_str(&data).map_err(|e| {
            tf!(
                "지갑 파일 파싱 실패: {e}",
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
        "지정한 RPC 가 다른 체인(id {got})에 붙어 있어요 — 고른 네트워크(id {want})와 달라서 잔액을 보여주지 않아요. 설정에서 RPC 를 비우거나 맞는 주소로 바꾸세요.",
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
        .map_err(|e| tf!("주소 파싱 실패: {e}", "Couldn't read that address: {e}"))?;

    let provider = ProviderBuilder::new()
        .connect(&effective_rpc_for(chain))
        .await
        .map_err(|e| {
            tf!(
                "RPC 연결 실패: {}",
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
                    "RPC 체인 확인 실패: {}",
                    "Couldn't check the RPC's chain: {}",
                    redact_urls(&e.to_string())
                )
            })?;
            rpc_chain_matches(got, want)
        },
        async {
            provider.get_balance(addr).await.map_err(|e| {
                tf!(
                    "ETH 잔액 조회 실패: {}",
                    "Couldn't read the ETH balance: {}",
                    redact_urls(&e.to_string())
                )
            })
        },
        async {
            usdc_contract.balanceOf(addr).call().await.map_err(|e| {
                tf!(
                    "USDC 잔액 조회 실패: {}",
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
                "USDC 단위 변환 실패: {e}",
                "Couldn't convert the USDC amount: {e}"
            )
        })?,
    })
}

/// 거래 내역 항목(GUI와 `policy::HistoryEntry` 공유).
pub use crate::policy::HistoryEntry;

/// 활성 계정의 최근 거래 내역을 최신순으로 최대 `limit`건 읽는다(보낸 기록 + 입금 기록 병합).
/// 본 파일이 부족하면 보관 파일까지 읽고, 소유자가 다른 기록은 제외하며 `detail`의 URL을 마스킹한다.
pub fn read_history(limit: usize) -> Vec<HistoryEntry> {
    let owner = active_account().map(|a| a.address).unwrap_or_default();
    let mut entries: Vec<HistoryEntry> = history_path()
        .map(|p| crate::policy::read_sent_history(&p, limit, &owner))
        .unwrap_or_default();
    for e in &mut entries {
        e.detail = redact_urls(&e.detail);
    }
    let mut list = crate::policy::merge_received(entries, &read_deposits());
    list.truncate(limit);
    list
}

/// 활성 계정의 입금 기록을 읽는다(`policy::deposits_of`, 소유자 주소 일치 항목만).
fn read_deposits() -> Vec<crate::policy::Deposit> {
    let (Ok(account), Ok(dir)) = (active_account(), jigap_dir()) else {
        return Vec::new();
    };
    let path = dir.join(account_file_name(&chain_file("deposits"), account.index));
    crate::policy::deposits_of(&path, &account.address)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RPC 체인 ID가 대상 체인과 다르면 에러를 반환한다.
    #[test]
    fn balance_refuses_other_chain_rpc() {
        assert!(rpc_chain_matches(84_532, 84_532).is_ok());
        assert!(rpc_chain_matches(8453, 8453).is_ok());
        assert!(rpc_chain_matches(8453, 84_532).is_err());
        assert!(rpc_chain_matches(1, 8453).is_err());
    }

    /// `EncMeta`는 `wallet.enc`에서 공개 필드만 역직렬화하고 암호문 필드는 무시한다.
    #[test]
    fn enc_meta_reads_address_and_ignores_secrets() {
        let json = r#"{
            "version": 2,
            "address": "0x8b7ba5077d261739f5FeBB31B10167671e590161",
            "salt": "c2FsdA==",
            "nonce": "bm9uY2U=",
            "ciphertext": "c2VjcmV0LW1uZW1vbmlj",
            "backed_up": true
        }"#;
        let m: EncMeta = serde_json::from_str(json).unwrap();
        assert_eq!(m.address, "0x8b7ba5077d261739f5FeBB31B10167671e590161");
        assert!(m.backed_up);
    }

    /// `EncMeta` 역직렬화와 계정 목록 정규화·활성 계정 폴백을 검증한다.
    #[test]
    fn enc_meta_accounts_normalize_like_gui() {
        let legacy: EncMeta = serde_json::from_str(
            r#"{"version":3,"address":"0xAbc","salt":"x","nonce":"y","ciphertext":"z"}"#,
        )
        .unwrap();
        assert_eq!(legacy.accounts().len(), 1);
        assert_eq!(legacy.active_account().address, "0xAbc");

        let m: EncMeta = serde_json::from_str(
            r#"{"version":3,"address":"0xZero","salt":"x","nonce":"y","ciphertext":"z",
                "accounts":[{"index":2,"address":"0xTwo","label":"AI"},{"index":0,"address":"0xStale"}],
                "active":2}"#,
        )
        .unwrap();
        let list = m.accounts();
        assert_eq!(list.iter().map(|a| a.index).collect::<Vec<_>>(), vec![0, 2]);
        assert_eq!(list[0].address, "0xZero");
        assert_eq!(m.active_account(), list[1]);
        let mut gone = m;
        gone.active = 9;
        assert_eq!(gone.active_account().index, 0);
    }

    /// `wallet.enc`가 없을 때만 계정 0으로 폴백하고 파일 오류는 에러로 유지한다.
    #[test]
    fn history_account_index_falls_back_to_zero_only_without_enc() {
        let broken = || Err::<Account, String>("broken".into());
        assert_eq!(history_account_index(false, broken), Ok(0));
        assert!(history_account_index(true, broken).is_err());
        let active = || {
            Ok(Account {
                index: 2,
                address: "0xabc".into(),
                label: String::new(),
            })
        };
        assert_eq!(history_account_index(true, active), Ok(2));
    }

    /// `backed_up`이 없는 구버전 `wallet.enc`는 기본값 `false`로 로드된다.
    #[test]
    fn enc_meta_defaults_backed_up_false() {
        let json = r#"{"version":2,"address":"0xabc","salt":"x","nonce":"y","ciphertext":"z"}"#;
        let m: EncMeta = serde_json::from_str(json).unwrap();
        assert!(!m.backed_up);
    }

    /// 평문 지갑 역직렬화 시 니모닉 필드를 무시하고 주소만 읽는다.
    #[test]
    fn legacy_meta_reads_only_address() {
        let json = r#"{"mnemonic":"word1 word2 ...","address":"0xdef"}"#;
        let m: LegacyMeta = serde_json::from_str(json).unwrap();
        assert_eq!(m.address, "0xdef");
    }

    /// 내역 `detail`의 URL과 API 키가 `[RPC]`로 마스킹되는지 검증한다.
    #[test]
    fn read_history_redacts_detail() {
        let e = HistoryEntry {
            ts: 1,
            token: "ETH".into(),
            to: "0xabc".into(),
            amount: "0".into(),
            status: "failed".into(),
            detail: "RPC 연결 실패: https://base.alchemy.com/v2/LEAKEDKEY".into(),
            settle_tx: String::new(),
            ..Default::default()
        };
        let red = redact_urls(&e.detail);
        assert!(!red.contains("LEAKEDKEY"), "{red}");
        assert_eq!(red, "RPC 연결 실패: [RPC]");
    }
}
