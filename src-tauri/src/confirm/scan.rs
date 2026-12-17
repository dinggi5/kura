use super::{CALL_WAIT, LOOKBACK_SECS};
use alloy::primitives::{keccak256, Address, B256};
use std::collections::VecDeque;
use std::future::IntoFuture;
use tokio::time::{timeout_at, Instant};

pub(super) const CHUNK: u64 = 1_000;
const CAP: usize = 512;
type RpcKey = (u64, B256);
type AuthKey = (Address, Address, B256);
type ScanKey = (RpcKey, AuthKey);

#[derive(PartialEq)]
pub(super) enum Phase {
    Window,
    Narrow,
    Historical,
}

pub(super) struct Cursor {
    pub phase: Phase,
    pub start: u64,
    pub next_from_block: u64,
    pub end: u64,
    pub canceled: bool,
}

#[derive(Default)]
pub(super) struct ScanCache {
    chunks: VecDeque<(RpcKey, u64)>,
    scans: VecDeque<(ScanKey, u64, Cursor)>,
}

impl ScanCache {
    pub fn prune(&mut self, now: u64) {
        self.scans
            .retain(|(_, ts, _)| now.saturating_sub(*ts) <= LOOKBACK_SECS);
    }

    pub fn budget(&mut self, chain_id: u64, url: &str) -> RpcBudget<'_> {
        // 인증 정보가 든 RPC 주소를 캐시에 남기지 않는다.
        let url = url.trim();
        let normalized = tauri::Url::parse(url).ok();
        let rpc = (
            chain_id,
            keccak256(normalized.as_ref().map_or(url, |u| u.as_str())),
        );
        let chunk = take(&mut self.chunks, |(key, _)| *key == rpc).map_or(CHUNK, |(_, n)| n);
        if self.chunks.len() == CAP {
            self.chunks.pop_front();
        }
        self.chunks.push_back((rpc, chunk));
        RpcBudget {
            remaining: 20,
            policy_epoch: None,
            deadline: Instant::now() + CALL_WAIT,
            rate_limited: false,
            rpc,
            chunk: &mut self.chunks.back_mut().unwrap().1,
            scans: &mut self.scans,
        }
    }
}

fn take<T>(entries: &mut VecDeque<T>, matches: impl Fn(&T) -> bool) -> Option<T> {
    let i = entries.iter().position(matches)?;
    entries.remove(i)
}

pub(super) struct RpcBudget<'a> {
    remaining: u8,
    pub(super) policy_epoch: Option<u64>,
    pub deadline: Instant,
    rate_limited: bool,
    rpc: RpcKey,
    pub chunk: &'a mut u64,
    scans: &'a mut VecDeque<(ScanKey, u64, Cursor)>,
}

impl RpcBudget<'_> {
    pub fn resume(&mut self, auth: AuthKey) -> Option<Cursor> {
        let key = (self.rpc, auth);
        take(self.scans, |(k, _, _)| *k == key).map(|(_, _, cursor)| cursor)
    }

    pub fn pause(&mut self, auth: AuthKey, ts: u64, cursor: Cursor) {
        if self.scans.len() == CAP {
            self.scans.pop_front();
        }
        self.scans.push_back(((self.rpc, auth), ts, cursor));
    }

    pub(super) fn note_error(&mut self, error: &str) {
        let msg = error.to_ascii_lowercase();
        self.rate_limited |=
            msg.contains("429") || msg.contains("rate limit") || msg.contains("too many requests");
    }

    pub(super) async fn extra<T, E: std::fmt::Display>(
        &mut self,
        call: impl IntoFuture<Output = Result<T, E>>,
    ) -> Result<T, RpcFailure> {
        if self.policy_epoch.is_some_and(|epoch| {
            let gate = &crate::finance::FINANCE_GATE;
            gate.seal_blocked() || gate.policy_epoch() != epoch
        }) || self.rate_limited
            || self.remaining == 0
            || Instant::now() >= self.deadline
        {
            return Err(RpcFailure::Paused);
        }
        self.remaining -= 1;
        match timeout_at(self.deadline, call).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(e)) => {
                let msg = e.to_string().to_ascii_lowercase();
                self.note_error(&msg);
                if self.rate_limited {
                    Err(RpcFailure::Paused)
                } else if msg.contains("range")
                    || msg.contains("too large")
                    || msg.contains("too many results")
                    || msg.contains("limit the query")
                {
                    Err(RpcFailure::Range)
                } else {
                    Err(RpcFailure::Failed)
                }
            }
            Err(_) => Err(RpcFailure::Paused),
        }
    }
}

pub(super) enum RpcFailure {
    Range,
    Paused,
    Failed,
}
