use super::{Account, EncMeta};
use crate::ts;
use alloy::{hex, primitives::Signature};
use kura_shared::{wallet_accounts_sign_message, WalletOwner};

fn unverified() -> String {
    ts!(
        "보조 계정 서명이 없거나 유효하지 않아 입금 주소를 표시하지 않습니다. 지갑 앱에서 비밀번호로 계정을 검증하십시오.",
        "The account signature is missing or invalid. Deposit addresses are hidden until you verify the accounts with your password in the wallet app."
    )
    .into()
}

fn invalid_active() -> String {
    ts!(
        "지갑 파일의 현재 계정이 계정 목록에 없어 입금 주소를 표시하지 않습니다. 지갑 앱에서 계정을 확인하십시오.",
        "The wallet's active account isn't in its account list. Deposit addresses are hidden until you verify the wallet in the wallet app."
    )
    .into()
}

pub(super) fn decode<const N: usize>(raw: Option<&str>) -> Result<[u8; N], String> {
    let raw = raw.ok_or_else(unverified)?;
    let bytes = hex::decode_to_array::<_, N>(raw).map_err(|_| unverified())?;
    if raw != hex::encode_prefixed(bytes) {
        return Err(unverified());
    }
    Ok(bytes)
}

impl EncMeta {
    pub(super) fn verified_accounts(&self) -> Result<(Vec<Account>, Account), String> {
        let mut list = kura_shared::normalize_accounts(&self.address, &self.accounts);
        let Some(active) = list.iter().find(|a| a.index == self.active).cloned() else {
            return Err(invalid_active());
        };
        if self.active == 0 {
            if list.len() == 1 && self.accounts_sig.is_none() {
                return Ok((list, active));
            }
            if self.version < 4 && self.wallet_id.is_none() && self.accounts_sig.is_none() {
                // 구형 지갑의 계정 0은 계속 사용하되 미검증 보조 주소는 목록에서도 숨긴다.
                list.truncate(1);
                return Ok((list, active));
            }
        }
        let owner = WalletOwner::parse(&self.address).map_err(|_| unverified())?;
        let id = decode::<16>(self.wallet_id.as_deref())?;
        let raw = decode::<65>(self.accounts_sig.as_deref())?;
        if id == [0; 16] || !matches!(raw[64], 27 | 28) {
            return Err(unverified());
        }
        let sig = Signature::from_raw(&raw).map_err(|_| unverified())?;
        let accounts = list
            .iter()
            .map(|a| WalletOwner::parse(&a.address).map(|addr| (a.index, addr.as_bytes20())))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| unverified())?;
        if sig.normalize_s().is_some()
            || sig
                .recover_address_from_msg(wallet_accounts_sign_message(&owner, &id, &accounts))
                .map_err(|_| unverified())?
                .into_array()
                != owner.as_bytes20()
        {
            return Err(unverified());
        }
        Ok((list, active))
    }
}
