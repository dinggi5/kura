// 홈에 추가한 ERC-20 토큰 — 체인별로 계약 주소 · 기호 · 소수 자릿수를 저장하고 잔액을 읽는다.
// 수동 송금은 이 목록에 있는 계약만 받는다. 결제 · 한도 · AI 경로는 목록을 쓰지 않는다.

mod registered;
pub(crate) use registered::registered;

use crate::chain::{active_chain, chain_file_name, ChainConfig, IERC20::balanceOfCall};
use crate::i18n::{tf, ts};
use crate::policy;
use crate::settings::{effective_rpc, redact_urls};
use crate::store::{data_dir, write_json};
use alloy::primitives::{utils::format_units, Address};
use alloy::providers::{CallItem, Provider};
use alloy::sol;
use alloy::sol_types::SolCall;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

// 잔액을 읽을 때마다 토큰 수만큼 RPC 를 부르므로 목록 길이를 묶는다.
pub(crate) const MAX_TOKENS: usize = 20;
const SYMBOL_MAX_CHARS: usize = 12;
// 실제 ERC-20 은 대부분 18 이하이며, 이보다 크면 표시 금액이 의미를 잃는다.
const MAX_DECIMALS: u8 = 36;
// 토큰을 읽지 못해도 ETH · USDC 잔액이 늦지 않도록 기다리는 시간을 묶는다.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
// 이름으로 홈의 진짜 자산을 흉내 내지 못하게 막는다. 비교는 기호 문자를 뺀 대문자로 한다.
const RESERVED: [&str; 2] = ["ETH", "WETH"];

sol! {
    #[sol(rpc)]
    interface IERC20Meta {
        function decimals() external view returns (uint8);
        function symbol() external view returns (string);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Token {
    pub(crate) address: String,
    pub(crate) symbol: String,
    pub(crate) decimals: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TokensFile {
    v: u8,
    tokens: Vec<Token>,
}

/// 홈에 보여 줄 토큰 한 줄. 이 토큰만 읽지 못했으면 `balance` 가 비고 나머지 잔액은 그대로 보인다.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TokenBalance {
    address: String,
    symbol: String,
    decimals: u8,
    balance: Option<String>,
}

pub(crate) fn clean_symbol(raw: &str) -> String {
    policy::sanitize_display_label(raw.trim(), SYMBOL_MAX_CHARS)
}

// 보이지 않는 문자 · 모양이 같은 다른 문자로 이름을 꾸미지 못하게 실제 토큰 기호가 쓰는 ASCII 만 받는다.
fn plain_symbol(symbol: &str) -> bool {
    symbol
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '$' | '+'))
}

fn reserved_symbol(symbol: &str) -> bool {
    let core = symbol
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    // USDC.e 같은 변형은 결제 자산으로 오인하기 쉬워 USDC 로 시작하면 모두 막는다.
    core.starts_with("USDC") || RESERVED.contains(&core.as_str())
}

pub(crate) fn check_meta(addr: &str, symbol: &str, decimals: u8) -> Result<Token, String> {
    let symbol = clean_symbol(symbol);
    if symbol.is_empty() || decimals > MAX_DECIMALS {
        return Err(ts!(
            "이 계약은 ERC-20 토큰 정보를 돌려주지 않습니다.",
            "This contract doesn't report ERC-20 token details."
        )
        .into());
    }
    if !plain_symbol(&symbol) {
        return Err(ts!(
            "토큰 기호에 쓸 수 없는 문자가 있어 추가하지 않았습니다.",
            "The token symbol has characters Kura doesn't show, so it wasn't added."
        )
        .into());
    }
    if reserved_symbol(&symbol) {
        return Err(tf!(
            "홈에 이미 있는 자산과 헷갈리는 이름({symbol})이라 추가하지 않았습니다.",
            "{symbol} looks like an asset already on Home, so it wasn't added."
        ));
    }
    Ok(Token {
        address: addr.to_string(),
        symbol,
        decimals,
    })
}

fn usdc_of(chain: ChainConfig) -> String {
    chain.usdc_address.to_string().to_lowercase()
}

// 앱 밖에서 고친 값도 화면에 닿기 전에 같은 규칙으로 걸러 낸다.
fn parse(raw: &str, chain: ChainConfig) -> Result<Vec<Token>, String> {
    let file: TokensFile = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if file.v != 1 {
        return Err(ts!(
            "지원하지 않는 토큰 목록 파일 버전입니다.",
            "Unsupported token list file version."
        )
        .into());
    }
    let mut out: Vec<Token> = Vec::new();
    for t in file.tokens {
        let Ok(addr) = policy::normalize_evm_address(&t.address) else {
            continue;
        };
        if addr == usdc_of(chain) || out.iter().any(|o| o.address == addr) {
            continue;
        }
        if let Ok(token) = check_meta(&addr, &t.symbol, t.decimals) {
            out.push(token);
        }
        if out.len() == MAX_TOKENS {
            break;
        }
    }
    Ok(out)
}

fn list_path(chain: ChainConfig) -> Result<PathBuf, String> {
    Ok(data_dir()?.join(chain_file_name(chain.chain_id, "tokens")))
}

static LIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn list_guard() -> std::sync::MutexGuard<'static, ()> {
    LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_unlocked(chain: ChainConfig) -> Result<Vec<Token>, String> {
    match fs::read_to_string(list_path(chain)?) {
        Ok(text) => parse(&text, chain),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

// 저장할 때 손상된 파일을 빈 목록으로 덮어쓰지 않는다. 읽을 때는 빈 목록이 되어 송금도 거절된다.
fn read_for_save(chain: ChainConfig) -> Result<Vec<Token>, String> {
    read_unlocked(chain).map_err(|_| {
        ts!(
            "토큰 목록 파일을 읽지 못해 저장하지 않았습니다.",
            "Couldn't read the token list file, so nothing was saved."
        )
        .into()
    })
}

fn write(chain: ChainConfig, tokens: Vec<Token>) -> Result<Vec<Token>, String> {
    write_json(
        list_path(chain)?,
        &TokensFile {
            v: 1,
            tokens: tokens.clone(),
        },
    )?;
    Ok(tokens)
}

pub(crate) fn tokens_for(chain: ChainConfig) -> Vec<Token> {
    let _guard = list_guard();
    read_unlocked(chain).unwrap_or_default()
}

fn invalid_address() -> String {
    ts!(
        "토큰 계약 주소가 올바르지 않습니다.",
        "That token contract address isn't valid."
    )
    .into()
}

fn normalize_new(chain: ChainConfig, addr: &str) -> Result<String, String> {
    let addr = policy::normalize_evm_address(addr).map_err(|_| invalid_address())?;
    if addr == usdc_of(chain) {
        return Err(ts!("USDC 는 이미 홈에 있습니다.", "USDC is already on Home.").into());
    }
    let current = tokens_for(chain);
    if current.iter().any(|t| t.address == addr) {
        return Err(ts!(
            "이미 추가한 토큰입니다.",
            "You've already added this token."
        )
        .into());
    }
    if current.len() >= MAX_TOKENS {
        return Err(tf!(
            "토큰은 {MAX_TOKENS}개까지 추가할 수 있습니다.",
            "You can add up to {MAX_TOKENS} tokens."
        ));
    }
    Ok(addr)
}

pub(crate) fn insert(chain: ChainConfig, token: Token) -> Result<Vec<Token>, String> {
    let _guard = list_guard();
    let mut tokens = read_for_save(chain)?;
    if tokens.iter().any(|t| t.address == token.address) {
        return Ok(tokens);
    }
    if tokens.len() >= MAX_TOKENS {
        return Err(tf!(
            "토큰은 {MAX_TOKENS}개까지 추가할 수 있습니다.",
            "You can add up to {MAX_TOKENS} tokens."
        ));
    }
    tokens.push(token);
    write(chain, tokens)
}

pub(crate) fn remove(chain: ChainConfig, addr: &str) -> Result<Vec<Token>, String> {
    let addr = policy::normalize_evm_address(addr).map_err(|_| invalid_address())?;
    let _guard = list_guard();
    let mut tokens = read_for_save(chain)?;
    let before = tokens.len();
    tokens.retain(|t| t.address != addr);
    if tokens.len() == before {
        return Ok(tokens);
    }
    write(chain, tokens)
}

fn rpc_error(e: impl std::fmt::Display) -> String {
    tf!(
        "RPC 서버에 연결하지 못했습니다: {}",
        "Couldn't reach the RPC server: {}",
        redact_urls(&e.to_string())
    )
}

fn check_expected_chain(chain: ChainConfig, expected_chain_id: Option<u64>) -> Result<(), String> {
    if let Some(expected) = expected_chain_id {
        if expected != chain.chain_id {
            return Err(ts!(
                "네트워크가 바뀌어 토큰 목록을 변경하지 않았습니다. 다시 시도하십시오.",
                "The network changed, so the token list wasn't updated. Try again."
            )
            .into());
        }
    }
    Ok(())
}

/// 계약에서 `decimals` · `symbol` 을 읽어 실제 ERC-20 인지 확인한 뒤 활성 체인 목록에 더한다.
#[tauri::command]
pub(crate) async fn add_token(
    address: String,
    expected_chain_id: Option<u64>,
) -> Result<Vec<Token>, String> {
    if crate::finance::FINANCE_GATE.seal_blocked() {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    let chain = active_chain();
    check_expected_chain(chain, expected_chain_id)?;
    let addr = normalize_new(chain, &address)?;
    let contract: Address = addr.parse().map_err(|e| format!("{e}"))?;
    let policy_epoch = crate::finance::FINANCE_GATE.policy_epoch();
    let url = effective_rpc(chain)?;
    let provider = crate::rpc_pool::provider(&url, policy_epoch).map_err(rpc_error)?;
    let got = provider.get_chain_id().await.map_err(|e| {
        if crate::rpc_pool::is_fatal_transport_error(&e) {
            crate::rpc_pool::invalidate_url(&url, policy_epoch);
        }
        rpc_error(e)
    })?;
    if got != chain.chain_id {
        return Err(tf!(
            "지정한 RPC 가 다른 체인(id {got})에 붙어 있어 토큰을 확인하지 않았습니다.",
            "The custom RPC is on a different chain (id {got}), so the token wasn't checked."
        ));
    }
    let meta = IERC20Meta::new(contract, &provider);
    let not_token = |_| -> String {
        ts!(
            "이 주소에서 ERC-20 토큰 정보를 읽지 못했습니다. 지금 네트워크의 토큰 계약 주소인지 확인하십시오.",
            "Couldn't read ERC-20 token details at this address. Check that it's a token contract on the current network."
        )
        .into()
    };
    let (decimals, symbol) = tokio::try_join!(
        async { meta.decimals().call().await.map_err(not_token) },
        async { meta.symbol().call().await.map_err(not_token) },
    )?;
    let token = check_meta(&addr, &symbol, decimals)?;
    if crate::finance::FINANCE_GATE.seal_blocked()
        || crate::finance::FINANCE_GATE.policy_epoch() != policy_epoch
    {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    if active_chain().chain_id != chain.chain_id {
        return Err(ts!(
            "확인하는 동안 네트워크가 바뀌어 추가하지 않았습니다.",
            "The network changed while checking, so the token wasn't added."
        )
        .into());
    }
    insert(chain, token)
}

#[tauri::command]
pub(crate) fn remove_token(
    address: String,
    expected_chain_id: Option<u64>,
) -> Result<Vec<Token>, String> {
    let chain = active_chain();
    check_expected_chain(chain, expected_chain_id)?;
    remove(chain, &address)
}

/// 저장한 토큰 잔액을 Multicall3 호출 하나로 읽는다. 한 토큰이 실패하거나 시간이 지나면 그 칸만 비운다.
pub(crate) async fn balances_of<P: Provider>(
    provider: &P,
    chain: ChainConfig,
    owner: Address,
) -> Vec<TokenBalance> {
    let tokens = tokens_for(chain);
    if tokens.is_empty() {
        return Vec::new();
    }
    let calls = tokens.iter().filter_map(|t| {
        let target: Address = t.address.parse().ok()?;
        let input = balanceOfCall { owner }.abi_encode().into();
        Some(CallItem::<balanceOfCall>::new(target, input).allow_failure(true))
    });
    let read = provider
        .multicall()
        .dynamic::<balanceOfCall>()
        .extend_calls(calls);
    let results = match tokio::time::timeout(READ_TIMEOUT, read.aggregate3()).await {
        Ok(Ok(results)) if results.len() == tokens.len() => results,
        _ => Vec::new(),
    };
    tokens
        .into_iter()
        .enumerate()
        .map(|(i, t)| TokenBalance {
            balance: results
                .get(i)
                .and_then(|r| r.as_ref().ok())
                .and_then(|raw| format_units(*raw, t.decimals).ok()),
            address: t.address,
            symbol: t.symbol,
            decimals: t.decimals,
        })
        .collect()
}

#[cfg(test)]
mod tests;
