// 입금 기록·커서 파일 입출력, 소유자 주소별 보관/복원, 중복 병합 및 ERC-20 Transfer 로그 변환.

use crate::policy::{self, Deposit};
use crate::store::{jigap_dir, write_json};
use alloy::primitives::{utils::format_units, Address, B256, U256};
use alloy::rpc::types::Log;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// keccak256("Transfer(address,address,uint256)").
pub(super) const TRANSFER_TOPIC: B256 =
    alloy::primitives::b256!("0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef");

/// 스캔 완료 구간 `(low, high]`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct Span {
    pub(super) low: u64,
    pub(super) high: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(super) struct ScanState {
    /// 커서 소유 주소.
    pub(super) address: String,
    /// 90일 백필 하한 블록.
    pub(super) floor: u64,
    /// USDC Transfer 로그 커서.
    pub(super) logs: Span,
    /// ETH 이분 탐색 커서.
    pub(super) eth: Span,
}

pub(super) fn deposits_path(chain_id: u64, index: u32) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::account_file_name(
        &policy::chain_file_name(chain_id, "deposits"),
        index,
    )))
}

pub(super) fn scan_path(chain_id: u64, index: u32) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::account_file_name(
        &policy::chain_file_name(chain_id, "deposit_scan"),
        index,
    )))
}

pub(super) fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &PathBuf) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 활성 체인·계정의 입금 기록을 최신순으로 반환한다.
pub(crate) fn read_deposits() -> Vec<Deposit> {
    let chain_id = crate::chain::active_chain().chain_id;
    let Ok(account) = crate::wallet::active_account() else {
        return Vec::new();
    };
    deposits_path(chain_id, account.index)
        .map(|p| policy::deposits_of(&p, &account.address))
        .unwrap_or_default()
}

/// 새 입금을 기존 목록에 중복 제거 후 최신순으로 병합하고 `(병합 목록, 추가 건수)`를 반환한다.
pub(super) fn merge_deposits(mut list: Vec<Deposit>, found: Vec<Deposit>) -> (Vec<Deposit>, usize) {
    let mut seen: HashSet<String> = list.iter().map(|d| d.key.clone()).collect();
    let mut added = 0;
    for d in found {
        if seen.insert(d.key.clone()) {
            list.push(d);
            added += 1;
        }
    }
    // 동일 시각 내역의 표시 순서를 고정하기 위해 블록·키 순으로 추가 정렬한다.
    list.sort_by(|a, b| {
        b.ts.cmp(&a.ts)
            .then(b.block.cmp(&a.block))
            .then(b.key.cmp(&a.key))
    });
    (list, added)
}

/// 다른 주소의 기존 기록을 보관하는 파일 경로(`deposits-8453.<addr>.json`).
fn aside_path(dp: &std::path::Path, address: &str) -> PathBuf {
    dp.with_extension(format!("{}.json", address.to_ascii_lowercase()))
}

/// 기록 파일의 소유자를 `address`로 맞춘다.
/// 다른 주소의 파일은 해당 주소의 보관 파일에 병합해 옮기고, `address`의 기존 보관 파일이 있으면 복원한다.
/// 읽기·파싱 실패 시 Err를 반환해 기존 기록 덮어쓰기를 방지한다.
pub(super) fn claim_owner(dp: &PathBuf, address: &str) -> Result<Vec<Deposit>, String> {
    let mut items = match policy::read_deposit_log(dp)? {
        Some(log) if log.address.eq_ignore_ascii_case(address) => return Ok(log.items),
        Some(log) => {
            let aside = aside_path(dp, &log.address);
            let kept = policy::read_deposit_log(&aside)?
                .map(|l| l.items)
                .unwrap_or_default();
            let (merged, _) = merge_deposits(kept, log.items);
            let moved = policy::DepositLog {
                address: log.address,
                items: merged,
            };
            write_json(aside, &moved)?;
            std::fs::remove_file(dp).map_err(|e| e.to_string())?;
            Vec::new()
        }
        None => Vec::new(),
    };
    let mine = aside_path(dp, address);
    if let Some(back) = policy::read_deposit_log(&mine)? {
        items = merge_deposits(items, back.items).0;
        let log = policy::DepositLog {
            address: address.to_string(),
            items: items.clone(),
        };
        // 본 파일 저장 후 보관 파일을 삭제해 중단 시에도 기록 유실을 방지한다.
        write_json(dp.clone(), &log)?;
        std::fs::remove_file(&mine).map_err(|e| e.to_string())?;
    }
    Ok(items)
}

/// 새로 찾은 입금을 소유자 검증 후 병합 저장하고 추가 건수를 반환한다.
pub(super) fn store_found(
    dp: &PathBuf,
    address: &str,
    found: Vec<Deposit>,
) -> Result<usize, String> {
    if found.is_empty() {
        return Ok(0);
    }
    let items = claim_owner(dp, address)?;
    let (items, n) = merge_deposits(items, found);
    if n > 0 {
        let log = policy::DepositLog {
            address: address.to_string(),
            items,
        };
        write_json(dp.clone(), &log)?;
    }
    Ok(n)
}

/// 최소 단위 금액을 소수점 끝 0을 제거한 십진 문자열로 포맷한다.
pub(super) fn fmt_amount(v: U256, decimals: u8) -> String {
    let s = format_units(v, decimals).unwrap_or_else(|_| v.to_string());
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn topic_addr(t: &B256) -> Address {
    Address::from_slice(&t[12..])
}

/// ERC-20 Transfer 로그를 `Deposit`으로 변환한다(0 금액·자가 전송·형식 불일치는 None).
pub(super) fn deposit_from_log(log: &Log, me: Address, decimals: u8, ts: u64) -> Option<Deposit> {
    let topics = log.topics();
    if topics.len() != 3 || topics[0] != TRANSFER_TOPIC || topic_addr(&topics[2]) != me {
        return None;
    }
    let from = topic_addr(&topics[1]);
    if from == me {
        return None;
    }
    let data = log.data().data.as_ref();
    if data.len() != 32 {
        return None;
    }
    let value = U256::from_be_slice(data);
    if value.is_zero() {
        return None; // 0 금액 Transfer(주소 오염 공격) 제외
    }
    let tx = log.transaction_hash?;
    let block = log.block_number?;
    Some(Deposit {
        ts,
        token: "USDC".into(),
        from: from.to_checksum(None),
        amount: fmt_amount(value, decimals),
        tx: format!("{tx:#x}"),
        block,
        key: format!("{tx:#x}:{}", log.log_index.unwrap_or(0)),
    })
}
