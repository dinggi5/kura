// 송금할 토큰을 등록 목록에서 계약 주소로 다시 찾는다. 화면이 보낸 기호·자릿수는 쓰지 않는다.
use super::{tokens_for, Token};
use crate::chain::ChainConfig;
use crate::policy::normalize_evm_address;
use crate::simulate::SimError;
use alloy::primitives::Address;

const UNREGISTERED: SimError = SimError::failed("TOKEN_UNREGISTERED");

pub(crate) fn registered(chain: ChainConfig, address: &str) -> Result<Token, SimError> {
    let address = normalize_evm_address(address).map_err(|_| UNREGISTERED)?;
    tokens_for(chain)
        .into_iter()
        .find(|t| t.address == address)
        .ok_or(UNREGISTERED)
}

impl Token {
    pub(crate) fn contract(&self) -> Result<Address, SimError> {
        self.address.parse().map_err(|_| UNREGISTERED)
    }

    /// 미리보기와 송금을 묶는 열쇠. 기호가 같은 다른 계약이나 자릿수가 바뀐 등록과 섞이지 않는다.
    pub(crate) fn review_key(&self) -> String {
        format!("erc20:{}:{}:{}", self.address, self.decimals, self.symbol)
    }
}
