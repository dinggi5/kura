// 서명 키가 없는 상태에서 승인 원본과 요청을 대조하고 전송에 필요한 필드를 채운다.
use crate::chain::{ChainConfig, IERC20};
use crate::limits::{parse_eth_nonneg, parse_usdc_nonneg};
use crate::simulate::{
    fees,
    rpc::{Rpc, Snapshot},
    transfer::CheckedTransfer,
    validate_payment, SimError,
};
use alloy::consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy::network::{
    eip2718::{Decodable2718, Encodable2718},
    EthereumWallet, NetworkTransactionBuilder,
};
use alloy::primitives::{Address, TxKind, U256};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use alloy::sol_types::SolCall;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asset {
    Eth,
    Usdc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Intent {
    pub asset: Asset,
    pub from: Address,
    pub to: Address,
    pub amount: U256,
}

impl Intent {
    pub(crate) fn parse(
        chain: ChainConfig,
        from: Address,
        token: &str,
        to: &str,
        amount: &str,
    ) -> Result<Self, SimError> {
        let invalid = SimError::failed("INVALID_PAYMENT");
        let to = super::parse_to_addr(to).map_err(|_| invalid)?;
        let (asset, amount) = match token {
            "ETH" => (Asset::Eth, parse_eth_nonneg(amount)),
            "USDC" => (Asset::Usdc, parse_usdc_nonneg(amount, chain.usdc_decimals)),
            _ => return Err(invalid),
        };
        let amount = amount.map_err(|_| invalid)?;
        validate_payment(from, to, amount)?;
        Ok(Self {
            asset,
            from,
            to,
            amount,
        })
    }

    /// ERC-8021 접미사 없는 순수 송금 요청(컨트랙트 ETH 사전 판별·x402 대리 시뮬레이션 공용).
    pub(crate) fn plain_request(self, chain: ChainConfig) -> TransactionRequest {
        let tx = TransactionRequest {
            from: Some(self.from),
            chain_id: Some(chain.chain_id),
            ..Default::default()
        };
        match self.asset {
            Asset::Eth => tx.to(self.to).value(self.amount),
            Asset::Usdc => tx.to(chain.usdc_address).value(U256::ZERO).input(
                IERC20::transferCall {
                    to: self.to,
                    amount: self.amount,
                }
                .abi_encode()
                .into(),
            ),
        }
    }

    pub(crate) fn request(self, chain: ChainConfig) -> TransactionRequest {
        let plain = self.plain_request(chain);
        let data = kura_shared::erc8021::append_kura_suffix(
            plain.input.input().map_or(&[], |b| b.as_ref()),
        );
        plain.input(data.into())
    }

    // 다시 조립한 요청과 전체 필드를 대조해 추가 인가, blob, 이중 calldata, 비인가 suffix를 거부한다.
    pub(super) fn read(
        chain: ChainConfig,
        from: Address,
        token: &str,
        mut tx: TransactionRequest,
    ) -> Result<Self, SimError> {
        let invalid = SimError::INVALID_TX;
        tx.from.get_or_insert(from);
        tx.chain_id.get_or_insert(chain.chain_id);
        let Some(TxKind::Call(to)) = tx.to else {
            return Err(invalid);
        };
        if token == "USDC" {
            tx.value.get_or_insert(U256::ZERO);
        }
        let value = tx.value.ok_or(invalid)?;
        let input = tx
            .input
            .unique_input()
            .map_err(|_| invalid)?
            .ok_or(invalid)?;
        let intent = parse_kura_call(chain, from, token, to, value, input)?;
        if tx != intent.request(chain) {
            return Err(invalid);
        }
        Ok(intent)
    }
}

fn parse_kura_call(
    chain: ChainConfig,
    from: Address,
    token: &str,
    to: Address,
    value: U256,
    input: &[u8],
) -> Result<Intent, SimError> {
    let invalid = SimError::INVALID_TX;
    let intent = match token {
        "ETH" if to != chain.usdc_address => {
            if input != kura_shared::erc8021::kura_data_suffix() {
                return Err(invalid);
            }
            Intent {
                asset: Asset::Eth,
                from,
                to,
                amount: value,
            }
        }
        "USDC" if to == chain.usdc_address && value.is_zero() => {
            let (recipient, amount) = decode_transfer(input)?;
            Intent {
                asset: Asset::Usdc,
                from,
                to: recipient,
                amount,
            }
        }
        _ => return Err(invalid),
    };
    validate_payment(from, intent.to, intent.amount)?;
    Ok(intent)
}

pub(crate) fn decode_transfer(data: &[u8]) -> Result<(Address, U256), SimError> {
    let payload = kura_shared::erc8021::strip_kura_suffix(data).ok_or(SimError::INVALID_TX)?;
    if payload.len() != 68 {
        return Err(SimError::INVALID_TX);
    }
    let call =
        IERC20::transferCall::abi_decode_validate(payload).map_err(|_| SimError::INVALID_TX)?;
    Ok((call.to, call.amount))
}

pub(crate) async fn unsigned(
    at: &Snapshot,
    chain: ChainConfig,
    intent: Intent,
    gas_limit_override: Option<u64>,
) -> Result<(TransactionRequest, u64), SimError> {
    let mut tx = intent.request(chain);
    let token = if intent.asset == Asset::Eth {
        "ETH"
    } else {
        "USDC"
    };
    if Intent::read(chain, intent.from, token, tx.clone())? != intent {
        return Err(SimError::INVALID_TX);
    }
    let (nonce, priority, estimate) =
        tokio::try_join!(at.nonce(intent.from), at.priority(), at.estimate(&tx))?;
    let limit = gas_limit_override.unwrap_or(estimate);
    if estimate == 0 || limit < estimate {
        return Err(SimError::failed("GAS_LIMIT"));
    }
    let (cap, tip) = fees::prices(at.head.base_fee_per_gas, priority)?;
    tx.nonce = Some(nonce);
    tx.gas = Some(limit);
    tx.max_fee_per_gas = Some(cap);
    tx.max_priority_fee_per_gas = Some(tip);
    Ok((tx, estimate))
}

fn verify_kura_tx(from: Address, tx: &TxEip1559) -> Result<(), SimError> {
    let invalid = SimError::INVALID_TX;
    if !tx.access_list.is_empty() {
        return Err(invalid);
    }
    let chain = crate::chain::chain_by_id(tx.chain_id).ok_or(invalid)?;
    let TxKind::Call(to) = tx.to else {
        return Err(invalid);
    };
    let token = if to == chain.usdc_address {
        "USDC"
    } else {
        "ETH"
    };
    parse_kura_call(chain, from, token, to, tx.value, tx.input.as_ref()).map_err(|_| invalid)?;
    Ok(())
}

pub(super) fn verify_envelope(
    raw: &[u8],
    request: &TransactionRequest,
) -> Result<TxEnvelope, SimError> {
    let invalid = SimError::INVALID_TX;
    let from = request.from.ok_or(invalid)?;
    let _ = request.input.unique_input().map_err(|_| invalid)?;
    let mut rest = raw;
    let decoded = TxEnvelope::decode_2718(&mut rest).map_err(|_| invalid)?;
    let expected = request.clone().build_1559().map_err(|_| invalid)?;
    verify_kura_tx(from, &expected)?;
    // 거래 유형과 서명 주체에 더해 nonce, 수수료, 체인, 수취인, 금액, ERC-8021 접미사 포함 입력까지 비교한다.
    if !rest.is_empty()
        || decoded.as_eip1559().map(|s| s.tx()) != Some(&expected)
        || decoded
            .signature()
            .recover_address_from_prehash(&expected.signature_hash())
            .map_err(|_| invalid)?
            != from
    {
        return Err(invalid);
    }
    Ok(decoded)
}

pub(crate) const DEFAULT_AUTO_FEE_WEI: u64 = 50_000_000_000_000_000;

pub(crate) fn parse_fee_wei(raw: Option<&str>) -> Result<U256, String> {
    let raw = raw
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or("REVIEW_CHANGED")?;
    U256::from_str_radix(raw, 10).map_err(|_| "REVIEW_CHANGED".into())
}

pub(super) async fn prepare_and_simulate(
    policy: &crate::seal::gate::VerifiedPolicy,
    chain: ChainConfig,
    intent: Intent,
    auto: bool,
    max_fee_wei: Option<U256>,
) -> Result<CheckedTransfer, super::SendError> {
    let checked = Box::pin(crate::simulate::transfer::checked_transfer(
        &policy.rpc_url,
        chain,
        intent,
        None,
    ))
    .await?;
    let cap = if auto && intent.asset == Asset::Usdc {
        let cap = crate::limits::parse_limit_eth(&policy.limits.single_eth, chain.testnet)?;
        if chain.testnet && cap.is_zero() {
            U256::from(DEFAULT_AUTO_FEE_WEI)
        } else {
            cap
        }
    } else {
        max_fee_wei.ok_or("REVIEW_CHANGED")?
    };
    if checked.fee_ceiling > cap {
        return Err("REVIEW_CHANGED".into());
    }
    Ok(checked)
}

pub(super) async fn sign(
    signer: &PrivateKeySigner,
    checked: CheckedTransfer,
) -> Result<(Rpc, String, u64, TxEnvelope, Vec<u8>), SimError> {
    let (request, provider, url, policy_epoch) = checked.into_parts();
    if request.from != Some(signer.address()) {
        return Err(SimError::INVALID_TX);
    }
    let wallet = EthereumWallet::from(signer.clone());
    let envelope = request
        .clone()
        .build(&wallet)
        .await
        .map_err(|_| SimError::failed("SIGNING"))?;
    let raw = envelope.encoded_2718();
    Ok((
        provider,
        url,
        policy_epoch,
        verify_envelope(&raw, &request)?,
        raw,
    ))
}
