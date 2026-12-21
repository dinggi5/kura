// 고정 블록 상태 위에서 거래를 로컬 EVM으로 직접 실행하고, 실행 전후 잔액·이벤트·인가 상태를 대조한다.
// EVM은 네트워크에 닿지 않는다. 모자란 상태는 실행이 끝난 뒤 같은 블록에서 읽고 처음부터 다시 실행한다.
mod expect;
mod state;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use expect::{authorization_warmup, authorized_transfer, eth_transfer, usdc_transfer};
pub(crate) use state::Known;

use super::{rpc::BlockHead, rpc::Snapshot, SimError};
use alloy::primitives::{Address, Bytes, Log, TxKind, U256};
use revm::{
    context::{result::ExecutionResult, Context, TxEnv},
    database::CacheDB,
    primitives::hardfork::SpecId,
    ExecuteCommitEvm, ExecuteEvm, MainBuilder, MainContext,
};
use state::{Missing, Reader};
use std::{cell::RefCell, collections::BTreeMap};

pub(super) const LOCAL_STATE: SimError = SimError::unavailable("LOCAL_STATE");
pub(super) const LOCAL_EXECUTION: SimError = SimError::failed("LOCAL_EXECUTION");
pub(super) const LOCAL_DIFF: SimError = SimError::mismatch("LOCAL_DIFF");

// 상태 의존 경로가 몇 단계 이어져도(프록시 → 구현 슬롯 → 구현 코드 → 저장소) 끝나는 횟수.
const MAX_ROUNDS: usize = 8;
// 수수료는 RPC 추정이 따로 맡는다. 로컬 실행은 가스 가격 0으로 값 이동만 본다.
const GAS_LIMIT: u64 = 1_000_000;

// 서명 뒤 오프라인 실행까지 같은 블록 상태를 쓰도록 묶어 둔다.
#[derive(Clone)]
pub(crate) struct LocalState {
    known: Known,
    head: BlockHead,
    chain_id: u64,
}

impl std::fmt::Debug for LocalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalState")
            .field("block", &self.head.number)
            .finish_non_exhaustive()
    }
}

// 실행 한 번의 결과. 잔액 변화는 실행 전 스냅샷과 비교한 값이다.
pub(super) struct Executed {
    pub output: Bytes,
    pub logs: Vec<Log>,
    pub balances: BTreeMap<Address, (U256, U256)>,
    pub storage: Vec<Address>,
}

pub(super) struct Session<'a> {
    evm: revm::handler::MainnetEvm<revm::handler::MainnetContext<CacheDB<Reader<'a>>>>,
    known: &'a Known,
}

impl Session<'_> {
    fn tx(&self, caller: Address, to: Address, value: U256, data: Bytes) -> TxEnv {
        TxEnv {
            caller,
            kind: TxKind::Call(to),
            value,
            data,
            gas_limit: GAS_LIMIT,
            gas_price: 0,
            chain_id: Some(self.evm.ctx.cfg.chain_id),
            ..Default::default()
        }
    }

    // 상태를 남기지 않는 조회. 되돌려지면 실패로 본다.
    pub(super) fn view(&mut self, to: Address, data: Vec<u8>) -> Result<Bytes, SimError> {
        let tx = self.tx(Address::ZERO, to, U256::ZERO, data.into());
        match self.evm.transact(tx).map_err(|_| LOCAL_EXECUTION)?.result {
            ExecutionResult::Success { output, .. } => Ok(output.into_data()),
            _ => Err(LOCAL_EXECUTION),
        }
    }

    // 되돌려졌는지만 확인한다. 잘못된 서명이 거부되는지 볼 때 쓴다.
    pub(super) fn reverts(
        &mut self,
        caller: Address,
        to: Address,
        data: Vec<u8>,
    ) -> Result<bool, SimError> {
        let tx = self.tx(caller, to, U256::ZERO, data.into());
        let result = self.evm.transact(tx).map_err(|_| LOCAL_EXECUTION)?.result;
        Ok(!result.is_success())
    }

    // 상태를 반영하는 실행. 이후 조회는 실행 뒤 상태를 본다.
    pub(super) fn exec(
        &mut self,
        caller: Address,
        to: Address,
        value: U256,
        data: Vec<u8>,
    ) -> Result<Executed, SimError> {
        let tx = self.tx(caller, to, value, data.into());
        let done = self.evm.transact(tx).map_err(|_| LOCAL_EXECUTION)?;
        let ExecutionResult::Success { output, logs, .. } = done.result else {
            return Err(LOCAL_EXECUTION);
        };
        let mut balances = BTreeMap::new();
        let mut storage = vec![];
        for (address, account) in &done.state {
            if !account.is_touched() {
                continue;
            }
            let before = self.known.balance(*address).unwrap_or_default();
            if account.info.balance != before {
                balances.insert(*address, (before, account.info.balance));
            }
            if account.is_created() || account.is_selfdestructed() {
                return Err(LOCAL_DIFF);
            }
            if account.storage.values().any(|slot| slot.is_changed()) {
                storage.push(*address);
            }
        }
        self.evm.commit(done.state);
        Ok(Executed {
            output: output.into_data(),
            logs,
            balances,
            storage,
        })
    }
}

impl LocalState {
    fn new(at: &Snapshot, chain_id: u64) -> Self {
        Self {
            known: Known::default(),
            head: at.head,
            chain_id,
        }
    }

    pub(super) fn synthetic(&mut self, address: Address) {
        self.known.synthetic(address);
    }

    // 한 번 실행하고 그 사이 비어 있던 상태 목록을 돌려준다.
    fn attempt<T>(
        &self,
        scenario: &impl Fn(&mut Session<'_>) -> Result<T, SimError>,
    ) -> (Result<T, SimError>, Missing) {
        let missing = RefCell::new(Missing::default());
        let reader = Reader {
            known: &self.known,
            missing: &missing,
        };
        let head = self.head;
        let chain_id = self.chain_id;
        let evm = Context::mainnet()
            .with_db(CacheDB::new(reader))
            .modify_cfg_chained(|cfg| {
                cfg.spec = SpecId::PRAGUE;
                cfg.chain_id = chain_id;
                // 조회용 호출자와 중계 계정은 실제 nonce가 없다. 전송 nonce는 RPC 단계에서 따로 확인한다.
                cfg.disable_nonce_check = true;
            })
            .modify_block_chained(|block| {
                block.number = U256::from(head.number);
                block.timestamp = U256::from(head.timestamp);
                block.basefee = 0;
                block.gas_limit = GAS_LIMIT;
            })
            .build_mainnet();
        let outcome = scenario(&mut Session {
            evm,
            known: &self.known,
        });
        (outcome, missing.into_inner())
    }

    // 고정 블록에서 상태를 채워 가며 실행한다. 비어 있던 항목이 하나라도 있으면 그 결과는 버린다.
    pub(super) async fn run<T>(
        &mut self,
        at: &Snapshot,
        scenario: impl Fn(&mut Session<'_>) -> Result<T, SimError>,
    ) -> Result<T, SimError> {
        for _ in 0..MAX_ROUNDS {
            let (outcome, missing) = self.attempt(&scenario);
            if missing.is_empty() {
                return outcome;
            }
            self.known.fetch(at, missing).await?;
        }
        Err(LOCAL_STATE)
    }

    // 서명 뒤에는 네트워크를 쓰지 않는다. 미리 읽은 상태로 끝나지 않으면 막는다.
    pub(super) fn offline<T>(
        &self,
        scenario: impl Fn(&mut Session<'_>) -> Result<T, SimError>,
    ) -> Result<T, SimError> {
        let (outcome, missing) = self.attempt(&scenario);
        if !missing.is_empty() {
            return Err(LOCAL_STATE);
        }
        outcome
    }

    pub(super) fn snapshot(at: &Snapshot, chain_id: u64) -> Self {
        Self::new(at, chain_id)
    }
}
