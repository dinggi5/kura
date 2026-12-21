// 고정 블록에서 읽은 상태만 담는다. 실행 중에 비어 있는 항목은 0으로 답하고 목록에 남겨, 실행이 끝난 뒤 같은 블록에서 한꺼번에 읽는다.
use super::super::{rpc::Snapshot, SimError};
use super::LOCAL_STATE;
use alloy::primitives::{Address, B256, U256};
use futures_util::future::try_join_all;
use revm::{
    bytecode::Bytecode,
    database_interface::{DBErrorMarker, DatabaseRef},
    state::AccountInfo,
};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};

// 한 번의 검증에서 읽을 수 있는 계정·슬롯 수. USDC 전송은 수십 개 안쪽이다.
const MAX_ITEMS: usize = 256;

#[derive(Clone, Default)]
pub(crate) struct Known {
    accounts: HashMap<Address, AccountInfo>,
    storage: HashMap<(Address, U256), U256>,
}

#[derive(Default)]
pub(super) struct Missing {
    accounts: BTreeSet<Address>,
    slots: BTreeSet<(Address, U256)>,
}

impl Missing {
    pub(super) fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.slots.is_empty()
    }
}

impl Known {
    // 합성 계정은 체인에 없는 주소에만 쓴다. 같은 주소를 읽어 온 값이 있으면 덮어쓰지 않는다.
    pub(super) fn synthetic(&mut self, address: Address) {
        self.accounts.entry(address).or_default();
    }

    pub(super) fn balance(&self, address: Address) -> Option<U256> {
        self.accounts.get(&address).map(|a| a.balance)
    }

    fn len(&self) -> usize {
        self.accounts.len() + self.storage.len()
    }

    pub(super) async fn fetch(&mut self, at: &Snapshot, missing: Missing) -> Result<(), SimError> {
        if self.len() + missing.accounts.len() + missing.slots.len() > MAX_ITEMS {
            return Err(LOCAL_STATE);
        }
        let accounts = try_join_all(missing.accounts.iter().map(|&a| async move {
            let (balance, nonce, code) =
                tokio::try_join!(at.balance(a), at.nonce_at(a), at.code(a))?;
            Ok::<_, SimError>((a, balance, nonce, code))
        }));
        let slots = try_join_all(missing.slots.iter().map(|&(a, slot)| async move {
            Ok::<_, SimError>(((a, slot), at.slot(a, slot).await?))
        }));
        let (accounts, slots) = tokio::try_join!(accounts, slots)?;
        for (address, balance, nonce, code) in accounts {
            let code = Bytecode::new_raw_checked(code).map_err(|_| LOCAL_STATE)?;
            self.accounts.insert(
                address,
                AccountInfo::default()
                    .with_balance(balance)
                    .with_nonce(nonce)
                    .with_code(code),
            );
        }
        self.storage.extend(slots);
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct Unsupported;

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unsupported state read")
    }
}
impl std::error::Error for Unsupported {}
impl DBErrorMarker for Unsupported {}

#[derive(Clone, Copy)]
pub(super) struct Reader<'a> {
    pub known: &'a Known,
    pub missing: &'a RefCell<Missing>,
}

impl DatabaseRef for Reader<'_> {
    type Error = Unsupported;

    fn basic_ref(&self, address: Address) -> Result<Option<AccountInfo>, Unsupported> {
        let info = self.known.accounts.get(&address).cloned();
        if info.is_none() {
            self.missing.borrow_mut().accounts.insert(address);
        }
        Ok(info)
    }

    // 계정을 돌려줄 때 코드를 함께 담으므로 해시로 코드를 찾는 경로는 쓰지 않는다.
    fn code_by_hash_ref(&self, _: B256) -> Result<Bytecode, Unsupported> {
        Err(Unsupported)
    }

    fn storage_ref(&self, address: Address, index: U256) -> Result<U256, Unsupported> {
        let value = self.known.storage.get(&(address, index)).copied();
        if value.is_none() {
            self.missing.borrow_mut().slots.insert((address, index));
        }
        Ok(value.unwrap_or_default())
    }

    // BLOCKHASH 는 전송 경로에 필요 없고, 고정 블록 밖의 상태라 거절한다.
    fn block_hash_ref(&self, _: u64) -> Result<B256, Unsupported> {
        Err(Unsupported)
    }
}
