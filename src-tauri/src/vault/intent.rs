// 금고 작업 입력을 도메인 규칙으로 정규화한다. 체인 상태와 무관한 거부는 RPC 전에 끝낸다.
use super::abi::{IKuraVault, IKuraVaultFactory, Policy, MAX_PERIOD_DURATION};
use super::{units_text, VaultAction, VaultPolicyInput, WithdrawAsset};
use crate::chain::{ChainConfig, IERC20};
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use crate::simulate::SimError;
use alloy::primitives::{keccak256, Address, B256, U256};
use alloy::sol_types::SolCall;

pub(super) const fn bad(code: &'static str) -> SimError {
    SimError::failed(code)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Withdraw {
    Usdc,
    Eth,
    Erc20(Address),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NormalizedVaultIntent {
    CreateVault { owner: Address, policy: Policy, salt: B256 },
    Deposit { vault: Address, amount: U256 },
    Pull { vault: Address, amount: U256 },
    SetPolicy { vault: Address, policy: Policy },
    Pause { vault: Address },
    Unpause { vault: Address },
    EmergencyWithdraw { vault: Address, asset: Withdraw, to: Address, amount: U256 },
}

pub(super) fn parse_address(raw: &str) -> Result<Address, SimError> {
    crate::policy::normalize_evm_address(raw)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or(bad("INVALID_ADDRESS"))
}

fn positive(amount: Result<U256, String>) -> Result<U256, SimError> {
    match amount {
        Ok(v) if v.is_zero() => Err(bad("ZERO_AMOUNT")),
        Ok(v) => Ok(v),
        Err(_) => Err(bad("INVALID_AMOUNT")),
    }
}

// 임의 토큰은 소수 자릿수를 신뢰할 수 없어 최소 단위 정수만 받는다.
fn raw_units(raw: &str) -> Result<U256, SimError> {
    if raw.is_empty() || raw.len() > 78 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad("INVALID_AMOUNT"));
    }
    positive(U256::from_str_radix(raw, 10).map_err(|e| e.to_string()))
}

pub(super) fn parse_salt(raw: &str) -> Result<B256, SimError> {
    raw.strip_prefix("0x")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|_| raw.parse().ok())
        .ok_or(bad("INVALID_SALT"))
}

/// 컨트랙트 `_validatePolicy` 와 같은 규칙에 즉시 만료·금고 자신 수취 거부를 더한다.
pub(super) fn parse_policy(
    input: &VaultPolicyInput,
    chain: ChainConfig,
    vault: Option<Address>,
) -> Result<Policy, SimError> {
    let spender = parse_address(&input.spender)?;
    let destination = parse_address(&input.destination)?;
    if vault == Some(destination) {
        return Err(bad("INVALID_DESTINATION"));
    }
    let limit = |raw: &str| {
        parse_usdc_nonneg(raw, chain.usdc_decimals)
            .ok()
            .and_then(|v| u128::try_from(v).ok())
            .ok_or(bad("INVALID_LIMITS"))
    };
    let (per_tx, period) = (limit(&input.per_tx_limit_usdc)?, limit(&input.period_limit_usdc)?);
    if per_tx > period {
        return Err(bad("INVALID_LIMITS"));
    }
    if input.period_duration_secs == 0 || input.period_duration_secs > MAX_PERIOD_DURATION {
        return Err(bad("INVALID_PERIOD_DURATION"));
    }
    let valid_until = match input.valid_until {
        None => u64::MAX,
        Some(0) => return Err(bad("INVALID_EXPIRY")),
        Some(v) => v,
    };
    Ok(Policy {
        spender,
        periodDuration: input.period_duration_secs,
        destination,
        validUntil: valid_until,
        perTxLimit: per_tx,
        periodLimit: period,
    })
}

impl NormalizedVaultIntent {
    pub(super) fn parse(action: &VaultAction, chain: ChainConfig) -> Result<Self, SimError> {
        let usdc = |raw: &str| positive(parse_usdc_nonneg(raw, chain.usdc_decimals));
        Ok(match action {
            VaultAction::CreateVault { owner, policy, salt } => Self::CreateVault {
                owner: parse_address(owner)?,
                policy: parse_policy(policy, chain, None)?,
                salt: parse_salt(salt)?,
            },
            VaultAction::Deposit { vault, amount_usdc } => Self::Deposit {
                vault: parse_address(vault)?,
                amount: usdc(amount_usdc)?,
            },
            VaultAction::Pull { vault, amount_usdc } => Self::Pull {
                vault: parse_address(vault)?,
                amount: usdc(amount_usdc)?,
            },
            VaultAction::SetPolicy { vault, policy } => {
                let vault = parse_address(vault)?;
                Self::SetPolicy {
                    vault,
                    policy: parse_policy(policy, chain, Some(vault))?,
                }
            }
            VaultAction::Pause { vault } => Self::Pause {
                vault: parse_address(vault)?,
            },
            VaultAction::Unpause { vault } => Self::Unpause {
                vault: parse_address(vault)?,
            },
            VaultAction::EmergencyWithdraw {
                vault,
                asset,
                to,
                amount,
            } => {
                let (vault, to) = (parse_address(vault)?, parse_address(to)?);
                if to == vault {
                    return Err(bad("INVALID_DESTINATION"));
                }
                let (asset, amount) = match asset {
                    WithdrawAsset::Usdc => (Withdraw::Usdc, usdc(amount)?),
                    WithdrawAsset::Eth => (Withdraw::Eth, positive(parse_eth_nonneg(amount))?),
                    WithdrawAsset::Erc20 { token_address } => {
                        let token = parse_address(token_address)?;
                        if token == chain.usdc_address {
                            return Err(bad("INVALID_TOKEN"));
                        }
                        (Withdraw::Erc20(token), raw_units(amount)?)
                    }
                };
                Self::EmergencyWithdraw {
                    vault,
                    asset,
                    to,
                    amount,
                }
            }
        })
    }

    pub(super) fn kind(&self) -> &'static str {
        match self {
            Self::CreateVault { .. } => "create_vault",
            Self::Deposit { .. } => "deposit",
            Self::Pull { .. } => "pull",
            Self::SetPolicy { .. } => "set_policy",
            Self::Pause { .. } => "pause",
            Self::Unpause { .. } => "unpause",
            Self::EmergencyWithdraw { .. } => "emergency_withdraw",
        }
    }

    pub(super) fn history_tag(&self) -> &'static str {
        match self {
            Self::CreateVault { .. } => "vault_create",
            Self::Deposit { .. } => "vault_deposit",
            Self::Pull { .. } => "vault_pull",
            Self::SetPolicy { .. } => "vault_policy",
            Self::Pause { .. } => "vault_pause",
            Self::Unpause { .. } => "vault_unpause",
            Self::EmergencyWithdraw { .. } => "vault_withdraw",
        }
    }

    pub(super) fn raw_abi(&self, chain: ChainConfig) -> Vec<u8> {
        match self {
            Self::CreateVault { owner, policy, salt } => IKuraVaultFactory::createVaultCall {
                owner: *owner,
                initialPolicy: policy.clone(),
                userSalt: *salt,
            }
            .abi_encode(),
            Self::Deposit { vault, amount } => IERC20::transferCall {
                to: *vault,
                amount: *amount,
            }
            .abi_encode(),
            Self::Pull { amount, .. } => IKuraVault::pullCall { amount: *amount }.abi_encode(),
            Self::SetPolicy { policy, .. } => IKuraVault::setPolicyCall {
                newPolicy: policy.clone(),
            }
            .abi_encode(),
            Self::Pause { .. } => IKuraVault::pauseCall {}.abi_encode(),
            Self::Unpause { .. } => IKuraVault::unpauseCall {}.abi_encode(),
            Self::EmergencyWithdraw { asset, to, amount, .. } => IKuraVault::emergencyWithdrawCall {
                asset: match asset {
                    Withdraw::Usdc => chain.usdc_address,
                    Withdraw::Eth => Address::ZERO,
                    Withdraw::Erc20(token) => *token,
                },
                to: *to,
                amount: *amount,
            }
            .abi_encode(),
        }
    }

    pub(super) fn target(&self, chain: ChainConfig, factory: Address) -> Address {
        match self {
            Self::CreateVault { .. } => factory,
            Self::Deposit { .. } => chain.usdc_address,
            Self::Pull { vault, .. }
            | Self::SetPolicy { vault, .. }
            | Self::Pause { vault }
            | Self::Unpause { vault }
            | Self::EmergencyWithdraw { vault, .. } => *vault,
        }
    }

    /// 체인·대상·순수 ABI 가 같으면 같은 작업이다(ABI 가 모든 입력 필드를 담는다).
    pub(super) fn digest(&self, chain: ChainConfig, factory: Address) -> B256 {
        let mut bytes = b"kura-vault-action-v1".to_vec();
        bytes.extend_from_slice(&chain.chain_id.to_be_bytes());
        bytes.extend_from_slice(self.target(chain, factory).as_slice());
        bytes.extend_from_slice(&self.raw_abi(chain));
        keccak256(bytes)
    }
}

/// 내역에 남길 표시값(토큰·상대 주소·금액).
#[derive(Clone, Debug)]
pub(super) struct HistoryMeta {
    pub token: String,
    pub to: String,
    pub amount: String,
}

pub(super) fn history_meta(intent: &NormalizedVaultIntent, chain: ChainConfig, to: Address) -> HistoryMeta {
    use NormalizedVaultIntent::*;
    let usdc = |v| ("USDC".to_string(), units_text(v, chain.usdc_decimals));
    let (token, amount) = match *intent {
        Deposit { amount, .. } | Pull { amount, .. } => usdc(amount),
        EmergencyWithdraw { asset, amount, .. } => match asset {
            Withdraw::Usdc => usdc(amount),
            Withdraw::Eth => ("ETH".into(), units_text(amount, 18)),
            Withdraw::Erc20(token) => (token.to_string(), amount.to_string()),
        },
        _ => ("VAULT".into(), "0".into()),
    };
    HistoryMeta { token, to: to.to_string(), amount }
}
