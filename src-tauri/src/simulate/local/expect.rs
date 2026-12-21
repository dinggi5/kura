// 거래 종류별로 로컬 실행 결과가 의도한 값 이동과 정확히 같은지 대조한다.
use super::{Executed, LocalState, Session, LOCAL_DIFF};
use crate::chain::{ChainConfig, IEIP3009, IERC20};
use crate::simulate::{authorization::AuthorizationPrecheck, rpc::Snapshot, SimError};
use alloy::primitives::{keccak256, Address, Bytes, Log, B256, U256};
use alloy::sol_types::{SolCall, SolEvent};
use std::collections::BTreeMap;

alloy::sol! {
    event Transfer(address indexed from, address indexed to, uint256 value);
    function transferWithAuthorization(
        address from, address to, uint256 value, uint256 validAfter, uint256 validBefore,
        bytes32 nonce, uint8 v, bytes32 r, bytes32 s
    ) external;
}

// 페이실리테이터를 대신하는 중계 주소. 체인에서 읽지 않고 빈 계정으로 둔다.
fn relayer() -> Address {
    Address::from_slice(&keccak256(b"kura.local-evm.relayer")[12..])
}

fn require(ok: bool) -> Result<(), SimError> {
    if ok {
        Ok(())
    } else {
        Err(LOCAL_DIFF)
    }
}

fn word(output: &Bytes) -> Result<U256, SimError> {
    require(output.len() == 32)?;
    Ok(U256::from_be_slice(output))
}

fn balance_of(s: &mut Session<'_>, usdc: Address, owner: Address) -> Result<U256, SimError> {
    word(&s.view(usdc, IERC20::balanceOfCall { owner }.abi_encode())?)
}

fn authorization_used(
    s: &mut Session<'_>,
    usdc: Address,
    authorizer: Address,
    nonce: B256,
) -> Result<bool, SimError> {
    let call = IEIP3009::authorizationStateCall { authorizer, nonce }.abi_encode();
    match word(&s.view(usdc, call)?)? {
        U256::ZERO => Ok(false),
        U256::ONE => Ok(true),
        _ => Err(LOCAL_DIFF),
    }
}

fn transfer_log(usdc: Address, from: Address, to: Address, value: U256) -> Log {
    Log {
        address: usdc,
        data: Transfer { from, to, value }.encode_log_data(),
    }
}

// 토큰 전송은 ETH를 옮기지 않고 USDC 저장소만 바꿔야 한다.
fn token_only(done: &Executed, usdc: Address) -> Result<(), SimError> {
    require(done.balances.is_empty() && done.storage.iter().all(|a| *a == usdc))
}

// 실행 전후 balanceOf 차이가 정확히 금액인지 본다. 실행 전 값은 RPC 조회값과도 같아야 한다.
struct Holders {
    from: U256,
    to: U256,
}

fn holders(
    s: &mut Session<'_>,
    usdc: Address,
    from: Address,
    to: Address,
) -> Result<Holders, SimError> {
    Ok(Holders {
        from: balance_of(s, usdc, from)?,
        to: balance_of(s, usdc, to)?,
    })
}

fn moved(
    s: &mut Session<'_>,
    usdc: Address,
    (from, to, amount): (Address, Address, U256),
    before: &Holders,
) -> Result<(), SimError> {
    let after = holders(s, usdc, from, to)?;
    require(
        before.from.checked_sub(amount) == Some(after.from)
            && before.to.checked_add(amount) == Some(after.to),
    )
}

pub(crate) async fn eth_transfer(
    at: &Snapshot,
    chain: ChainConfig,
    from: Address,
    to: Address,
    value: U256,
) -> Result<(), SimError> {
    let mut state = LocalState::snapshot(at, chain.chain_id);
    state
        .run(at, |s| {
            let done = s.exec(from, to, U256::ZERO.saturating_add(value), vec![])?;
            let before = |a| s.known.balance(a).unwrap_or_default();
            let expected = BTreeMap::from([
                (
                    from,
                    (
                        before(from),
                        before(from).checked_sub(value).ok_or(LOCAL_DIFF)?,
                    ),
                ),
                (
                    to,
                    (before(to), before(to).checked_add(value).ok_or(LOCAL_DIFF)?),
                ),
            ]);
            require(
                done.output.is_empty()
                    && done.logs.is_empty()
                    && done.storage.is_empty()
                    && done.balances == expected,
            )
        })
        .await
}

fn transfer_scenario(
    s: &mut Session<'_>,
    usdc: Address,
    (from, to, amount): (Address, Address, U256),
    rpc: (U256, U256),
) -> Result<(), SimError> {
    let before = holders(s, usdc, from, to)?;
    require(before.from == rpc.0 && before.to == rpc.1)?;
    let data = IERC20::transferCall { to, amount }.abi_encode();
    let done = s.exec(from, usdc, U256::ZERO, data)?;
    require(word(&done.output)? == U256::ONE)?;
    require(done.logs == [transfer_log(usdc, from, to, amount)])?;
    token_only(&done, usdc)?;
    moved(s, usdc, (from, to, amount), &before)
}

// `rpc` 는 RPC eth_call 로 읽은 (보내는 쪽, 받는 쪽) 잔액이다. 로컬 실행과 어긋나면 막는다.
pub(crate) async fn usdc_transfer(
    at: &Snapshot,
    chain: ChainConfig,
    (from, to, amount): (Address, Address, U256),
    rpc: (U256, U256),
) -> Result<LocalState, SimError> {
    let usdc = chain.usdc_address;
    let mut state = LocalState::snapshot(at, chain.chain_id);
    state
        .run(at, |s| transfer_scenario(s, usdc, (from, to, amount), rpc))
        .await?;
    Ok(state)
}

fn authorization_call(draft: &AuthorizationPrecheck, signature: &[u8; 65]) -> Vec<u8> {
    transferWithAuthorizationCall {
        from: draft.from,
        to: draft.to,
        value: draft.value,
        validAfter: draft.valid_after,
        validBefore: draft.valid_before,
        nonce: draft.nonce,
        v: signature[64],
        r: B256::from_slice(&signature[..32]),
        s: B256::from_slice(&signature[32..64]),
    }
    .abi_encode()
}

// 서명 전: 일반 전송 실행에 더해 도메인·인가 상태를 로컬에서 읽고, 잘못된 서명이 거부되는지 본다.
// 이 과정에서 서명 검증 경로가 읽는 상태가 모두 채워져, 서명 뒤 실행은 네트워크 없이 끝난다.
pub(crate) async fn authorization_warmup(
    at: &Snapshot,
    chain: ChainConfig,
    draft: &AuthorizationPrecheck,
    rpc: (U256, U256),
    separator: B256,
) -> Result<LocalState, SimError> {
    let usdc = chain.usdc_address;
    let mut state = LocalState::snapshot(at, chain.chain_id);
    state.synthetic(relayer());
    let draft = *draft;
    let junk = {
        let mut sig = [0x11u8; 65];
        sig[64] = 27;
        authorization_call(&draft, &sig)
    };
    state
        .run(at, |s| {
            let domain = s.view(usdc, IERC20::DOMAIN_SEPARATORCall {}.abi_encode())?;
            require(domain.as_ref() == separator.as_slice())?;
            require(!authorization_used(s, usdc, draft.from, draft.nonce)?)?;
            require(s.reverts(relayer(), usdc, junk.clone())?)?;
            transfer_scenario(s, usdc, (draft.from, draft.to, draft.value), rpc)
        })
        .await?;
    Ok(state)
}

// 서명 뒤: 실제 서명으로 transferWithAuthorization 을 오프라인 실행해 이벤트·잔액·인가 상태를 대조한다.
pub(crate) fn authorized_transfer(
    state: &LocalState,
    chain: ChainConfig,
    draft: &AuthorizationPrecheck,
    signature: &[u8; 65],
) -> Result<(), SimError> {
    let usdc = chain.usdc_address;
    require(state.chain_id == chain.chain_id)?;
    let data = authorization_call(draft, signature);
    let (from, to, value) = (draft.from, draft.to, draft.value);
    state.offline(|s| {
        let before = holders(s, usdc, from, to)?;
        require(!authorization_used(s, usdc, from, draft.nonce)?)?;
        let done = s.exec(relayer(), usdc, U256::ZERO, data.clone())?;
        let used = Log {
            address: usdc,
            data: IEIP3009::AuthorizationUsed {
                authorizer: from,
                nonce: draft.nonce,
            }
            .encode_log_data(),
        };
        let mut logs = done.logs.clone();
        logs.sort_by_key(|l| l.data.topics()[0]);
        let mut expected = vec![used, transfer_log(usdc, from, to, value)];
        expected.sort_by_key(|l| l.data.topics()[0]);
        require(done.output.is_empty() && logs == expected)?;
        token_only(&done, usdc)?;
        require(authorization_used(s, usdc, from, draft.nonce)?)?;
        moved(s, usdc, (from, to, value), &before)
    })
}
