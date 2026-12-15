// 온체인 입금 스캔 — 활성 체인·계정으로 수신된 USDC(Transfer 로그)와 ETH(잔액·논스 이분 탐색)를 기록한다.
//
// 외부 익스플로러 API 대신 설정된 RPC만 사용하며, 최근 90일 백필과 신규 블록 추적을 병행한다.
// 커서(`deposit_scan*.json`)는 입금 기록 저장 후 전진시켜 중복 키 제거로 재스캔 안전성을 보장한다.
//
// 제한 및 필터:
// - 논스가 변한 블록의 컨트랙트 내부 ETH 전송은 지출과 구분할 수 없어 직접 거래만 기록한다.
// - 0 금액 Transfer는 주소 오염 공격 방지를 위해 제외한다.

use alloy::primitives::{utils::format_units, Address, B256, U256};
use alloy::providers::{Provider, ProviderBuilder};
use alloy::rpc::types::{Filter, Log};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::chain::{chain_by_id, with_pinned_chain, ChainConfig};
use crate::policy;
use crate::settings::effective_rpc;
use crate::store::{jigap_dir, write_json};

/// keccak256("Transfer(address,address,uint256)").
const TRANSFER_TOPIC: B256 =
    alloy::primitives::b256!("0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef");

/// 과거 백필 범위(90일, 초).
const BACKFILL_SECS: u64 = 90 * 24 * 60 * 60;
/// 재구성(reorg) 방지를 위해 최신 블록에서 제외할 확인 수.
const CONFIRMATIONS: u64 = 3;
/// ETH 이분 탐색 1회 최대 구간(Base 2초 블록 기준 약 1일).
const ETH_WINDOW: u64 = 43_200;
/// 1회 스캔 실행 시간 상한.
const TICK_BUDGET: Duration = Duration::from_secs(20);
/// RPC 호출 간 최소 대기 시간(429 시 체인별 지수 백오프, 20회 연속 성공 시 점진 축소).
const CALL_GAP: Duration = Duration::from_millis(80);
const MAX_GAP: Duration = Duration::from_secs(2);
/// 체인 ID별 학습된 RPC 호출 간격(ms).
static PACE_MS: std::sync::LazyLock<std::sync::Mutex<HashMap<u64, u64>>> =
    std::sync::LazyLock::new(Default::default);

fn learned_gap(chain_id: u64) -> Duration {
    let ms = PACE_MS
        .lock()
        .map(|m| m.get(&chain_id).copied())
        .ok()
        .flatten();
    ms.map(Duration::from_millis)
        .unwrap_or(CALL_GAP)
        .clamp(CALL_GAP, MAX_GAP)
}

fn remember_gap(chain_id: u64, gap: Duration) {
    if let Ok(mut m) = PACE_MS.lock() {
        m.insert(chain_id, gap.as_millis() as u64);
    }
}

/// RPC 오류 문자열이 요청 속도 제한(429)인지 판별한다.
fn is_rate_limited(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    e.contains("429") || e.contains("rate limit") || e.contains("too many requests")
}

/// 입금 기록 1건(정본 타입은 `policy::Deposit`).
pub(crate) use crate::policy::Deposit;

/// 스캔 완료 구간 `(low, high]`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
struct Span {
    low: u64,
    high: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct ScanState {
    /// 커서 소유 주소.
    address: String,
    /// 90일 백필 하한 블록.
    floor: u64,
    /// USDC Transfer 로그 커서.
    logs: Span,
    /// ETH 이분 탐색 커서.
    eth: Span,
}

fn deposits_path(chain_id: u64, index: u32) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::account_file_name(
        &policy::chain_file_name(chain_id, "deposits"),
        index,
    )))
}

fn scan_path(chain_id: u64, index: u32) -> Result<PathBuf, String> {
    Ok(jigap_dir()?.join(policy::account_file_name(
        &policy::chain_file_name(chain_id, "deposit_scan"),
        index,
    )))
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &PathBuf) -> T {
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
fn merge_deposits(mut list: Vec<Deposit>, found: Vec<Deposit>) -> (Vec<Deposit>, usize) {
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
fn claim_owner(dp: &PathBuf, address: &str) -> Result<Vec<Deposit>, String> {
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
fn store_found(dp: &PathBuf, address: &str, found: Vec<Deposit>) -> Result<usize, String> {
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
fn fmt_amount(v: U256, decimals: u8) -> String {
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
fn deposit_from_log(log: &Log, me: Address, decimals: u8, ts: u64) -> Option<Deposit> {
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

// ─────────────────────────────── ETH 이분 탐색 ───────────────────────────────

/// 단일 블록 내 본인 주소로의 성공한 직접 ETH 송금.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DirectIn {
    pub tx: String,
    pub from: Address,
    pub value: U256,
}

/// ETH 이분 탐색용 체인 조회 인터페이스.
pub(crate) trait EthView {
    /// 블록 n 끝 시점의 (잔액, 논스).
    async fn state(&mut self, n: u64) -> Result<(U256, u64), String>;
    /// 블록 n의 타임스탬프와 성공한 직접 ETH 입금 목록.
    async fn direct_in(&mut self, n: u64) -> Result<(u64, Vec<DirectIn>), String>;
}

/// 구간 `(a, b]`의 ETH 입금을 이분 탐색으로 찾는다.
pub(crate) async fn eth_deposits_between<V: EthView>(
    view: &mut V,
    a: u64,
    sa: (U256, u64),
    b: u64,
    sb: (U256, u64),
) -> Result<Vec<Deposit>, String> {
    let mut out = Vec::new();
    // async 재귀 박싱을 피하기 위해 명시적 스택을 사용한다.
    let mut stack = vec![(a, sa, b, sb)];
    while let Some((a, sa, b, sb)) = stack.pop() {
        if b <= a {
            continue;
        }
        let same_nonce = sa.1 == sb.1;
        // 논스가 동일하면 지출이 없으므로 잔액이 같을 때 입금 0이 확정된다.
        if same_nonce && sa.0 == sb.0 {
            continue;
        }
        if b == a + 1 {
            let (ts, direct) = view.direct_in(b).await?;
            let mut direct_sum = U256::ZERO;
            for d in &direct {
                direct_sum += d.value;
                out.push(Deposit {
                    ts,
                    token: "ETH".into(),
                    from: d.from.to_checksum(None),
                    amount: fmt_amount(d.value, 18),
                    tx: d.tx.clone(),
                    block: b,
                    key: format!("eth:{}", d.tx),
                });
            }
            // 논스 변동 없이 잔액 증가분이 직접 입금 합보다 크면 차액을 컨트랙트 내부 전송으로 기록한다.
            if same_nonce && sb.0 > sa.0 {
                let rest = sb.0 - sa.0;
                if rest > direct_sum {
                    out.push(Deposit {
                        ts,
                        token: "ETH".into(),
                        from: String::new(),
                        amount: fmt_amount(rest - direct_sum, 18),
                        tx: String::new(),
                        block: b,
                        key: format!("eth-int:{b}"),
                    });
                }
            }
            continue;
        }
        let mid = a + (b - a) / 2;
        let sm = view.state(mid).await?;
        stack.push((mid, sm, b, sb));
        stack.push((a, sa, mid, sm));
    }
    Ok(out)
}

// ─────────────────────────────── RPC 연동 ───────────────────────────────

/// 호출 간격 조절과 블록 시각·상태 캐시를 포함한 스캔용 RPC 래퍼.
struct Rpc<P> {
    provider: P,
    me: Address,
    chain_id: u64,
    /// 현재 체인의 호출 간격과 연속 성공 횟수.
    gap: Duration,
    calm: u32,
    last_call: Option<Instant>,
    block_ts: HashMap<u64, u64>,
    /// 블록별 (잔액, 논스) 캐시.
    states: HashMap<u64, (U256, u64)>,
}

impl<P: Provider> Rpc<P> {
    /// 속도 제한 오류 시 간격을 2배(최대 MAX_GAP)로 늘리고 대기한 뒤 true를 반환한다.
    async fn back_off(&mut self, e: &str) -> bool {
        if !is_rate_limited(e) {
            return false;
        }
        self.gap = (self.gap * 2).min(MAX_GAP);
        self.calm = 0;
        remember_gap(self.chain_id, self.gap);
        tokio::time::sleep(Duration::from_secs(2)).await;
        true
    }

    async fn pace(&mut self) {
        // 20회 연속 성공 시 백오프된 호출 간격을 점진적으로 줄인다.
        self.calm += 1;
        if self.calm >= 20 && self.gap > CALL_GAP {
            self.gap = (self.gap * 3 / 4).max(CALL_GAP);
            self.calm = 0;
            remember_gap(self.chain_id, self.gap);
        }
        if let Some(t) = self.last_call {
            let left = self.gap.saturating_sub(t.elapsed());
            if !left.is_zero() {
                tokio::time::sleep(left).await;
            }
        }
        self.last_call = Some(Instant::now());
    }

    async fn block_json(&mut self, n: u64, full: bool) -> Result<serde_json::Value, String> {
        self.pace().await;
        // Base OP 예치 거래(type 0x7E) 호환을 위해 블록을 원시 JSON으로 조회한다.
        let v: serde_json::Value = self
            .provider
            .raw_request("eth_getBlockByNumber".into(), (format!("{n:#x}"), full))
            .await
            .map_err(|e| e.to_string())?;
        if let Some(ts) = v.get("timestamp").and_then(hex_u64) {
            self.block_ts.insert(n, ts);
        }
        Ok(v)
    }

    async fn block_ts(&mut self, n: u64) -> Result<u64, String> {
        if let Some(t) = self.block_ts.get(&n) {
            return Ok(*t);
        }
        let v = self.block_json(n, false).await?;
        v.get("timestamp")
            .and_then(hex_u64)
            .ok_or_else(|| format!("블록 {n} 시각 없음"))
    }

    async fn logs(&mut self, token: Address, from: u64, to: u64) -> Result<Vec<Log>, String> {
        self.pace().await;
        let filter = Filter::new()
            .address(token)
            .event_signature(TRANSFER_TOPIC)
            .topic2(self.me.into_word())
            .from_block(from)
            .to_block(to);
        self.provider
            .get_logs(&filter)
            .await
            .map_err(|e| e.to_string())
    }
}

fn hex_u64(v: &serde_json::Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

fn hex_u256(v: &serde_json::Value) -> Option<U256> {
    U256::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

impl<P: Provider> EthView for Rpc<P> {
    async fn state(&mut self, n: u64) -> Result<(U256, u64), String> {
        if let Some(s) = self.states.get(&n) {
            return Ok(*s);
        }
        self.pace().await;
        let bal = self
            .provider
            .get_balance(self.me)
            .block_id(n.into())
            .await
            .map_err(|e| e.to_string())?;
        self.pace().await;
        let nonce = self
            .provider
            .get_transaction_count(self.me)
            .block_id(n.into())
            .await
            .map_err(|e| e.to_string())?;
        self.states.insert(n, (bal, nonce));
        Ok((bal, nonce))
    }

    async fn direct_in(&mut self, n: u64) -> Result<(u64, Vec<DirectIn>), String> {
        let v = self.block_json(n, true).await?;
        let ts = v
            .get("timestamp")
            .and_then(hex_u64)
            .ok_or_else(|| format!("블록 {n} 시각 없음"))?;
        let mut out = Vec::new();
        // 응답 필드 누락을 빈 목록으로 처리하면 커서가 전진해 입금을 영구 누락하므로 오류로 중단한다.
        let txs = v
            .get("transactions")
            .and_then(|t| t.as_array())
            .ok_or_else(|| format!("블록 {n} 거래 목록 없음"))?;
        for tx in txs {
            // full tx 객체가 아니거나 주소 파싱에 실패하면 누락 방지를 위해 오류를 반환한다.
            if !tx.is_object() {
                return Err(format!("블록 {n} 거래가 객체가 아님"));
            }
            let to = match tx.get("to") {
                Some(serde_json::Value::Null) => None,
                Some(t) => Some(
                    t.as_str()
                        .and_then(|s| s.parse::<Address>().ok())
                        .ok_or_else(|| format!("블록 {n} 거래 받는 주소를 못 읽음"))?,
                ),
                None => return Err(format!("블록 {n} 거래 받는 주소 없음")),
            };
            let from = tx
                .get("from")
                .and_then(|t| t.as_str())
                .and_then(|s| s.parse::<Address>().ok())
                .ok_or_else(|| format!("블록 {n} 거래 보낸 주소를 못 읽음"))?;
            let value = tx.get("value").and_then(hex_u256);
            let hash = tx
                .get("hash")
                .and_then(|h| h.as_str())
                .unwrap_or_default()
                .to_string();
            let Some(to) = to else {
                continue; // 컨트랙트 생성
            };
            if to != self.me || from == self.me {
                continue;
            }
            let Some(value) = value else {
                return Err(format!("블록 {n} 거래 금액을 못 읽음"));
            };
            if value.is_zero() {
                continue;
            }
            if hash.is_empty() {
                return Err(format!("블록 {n} 거래 해시 없음"));
            }
            // 실패한 거래는 ETH가 이동하지 않으므로 영수증 상태로 걸러낸다.
            self.pace().await;
            let r: serde_json::Value = self
                .provider
                .raw_request("eth_getTransactionReceipt".into(), (hash.clone(),))
                .await
                .map_err(|e| e.to_string())?;
            // 영수증 상태가 불명확하면 건너뛰지 않고 오류를 반환해 다음 회차에 재시도한다.
            match r.get("status").and_then(hex_u64) {
                Some(1) => {}
                Some(_) => continue, // 실패한 거래 제외
                None => return Err(format!("거래 {hash} 영수증 상태를 모름")),
            }
            out.push(DirectIn {
                tx: hash,
                from,
                value,
            });
        }
        Ok((ts, out))
    }
}

/// RPC 오류가 `eth_getLogs` 블록 범위 초과인지 판별한다.
fn is_range_error(e: &str) -> bool {
    // "limit"만 검사하면 rate limit과 혼동되므로 range·too large 기준으로 판별한다.
    let e = e.to_ascii_lowercase();
    (e.contains("range") && !e.contains("rate")) || e.contains("too large")
}

/// 체인별 초기 `eth_getLogs` 청크 크기(초과 오류 시 절반으로 축소).
fn initial_chunk(chain: &ChainConfig) -> u64 {
    match chain.chain_id {
        policy::BASE_MAINNET_ID => 2_000,
        _ => 1_000,
    }
}

/// 최근 10만 블록의 평균 간격으로 90일 전 하한 블록을 추정한다.
async fn floor_block<P: Provider>(rpc: &mut Rpc<P>, tip: u64) -> Result<u64, String> {
    let back = tip.min(100_000);
    if back == 0 {
        return Ok(0);
    }
    let t1 = rpc.block_ts(tip).await?;
    let t0 = rpc.block_ts(tip - back).await?;
    let per_block = (t1.saturating_sub(t0)) as f64 / back as f64;
    if per_block <= 0.0 {
        return Ok(tip.saturating_sub(back));
    }
    let blocks = (BACKFILL_SECS as f64 / per_block) as u64;
    Ok(tip.saturating_sub(blocks))
}

/// 1회 스캔 결과.
#[derive(Default, Debug)]
pub(crate) struct TickResult {
    pub added: usize,
    /// 90일 백필과 최신 블록 추적을 모두 완료했는지 여부.
    pub caught_up: bool,
}

/// 활성 체인·계정으로 1회 입금 스캔을 실행한다(시작 시점의 체인·계정에 고정).
pub(crate) async fn scan_once() -> Result<TickResult, String> {
    if crate::wallet::needs_setup() {
        return Ok(TickResult {
            caught_up: true,
            ..Default::default()
        });
    }
    let account = crate::wallet::active_account()?;
    let chain = crate::chain::active_chain();
    let url = effective_rpc();
    with_pinned_chain(
        chain.chain_id,
        scan_with(chain, account.index, account.address, url),
    )
    .await
}

async fn scan_with(
    chain: ChainConfig,
    index: u32,
    address: String,
    url: String,
) -> Result<TickResult, String> {
    let me: Address = address.parse().map_err(|e| format!("주소: {e}"))?;
    let provider = ProviderBuilder::new()
        .connect(&url)
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    // RPC 체인 ID를 검증해 타 체인 입금이 현재 체인 기록에 섞이는 것을 막는다.
    let got = provider
        .get_chain_id()
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    if chain_by_id(got).map(|c| c.chain_id) != Some(chain.chain_id) {
        return Err(format!("RPC 체인 {got} ≠ {}", chain.chain_id));
    }
    let mut rpc = Rpc {
        provider,
        me,
        chain_id: chain.chain_id,
        gap: learned_gap(chain.chain_id),
        calm: 0,
        last_call: None,
        block_ts: HashMap::new(),
        states: HashMap::new(),
    };
    let started = Instant::now();
    let dp = deposits_path(chain.chain_id, index)?;
    let sp = scan_path(chain.chain_id, index)?;

    rpc.pace().await;
    let head = rpc
        .provider
        .get_block_number()
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    let tip = head.saturating_sub(CONFIRMATIONS);

    // 새 입금이 없어도 이전 주소의 기록을 분리하고 기존 보관분을 복원하도록 매 회차 소유자를 맞춘다.
    claim_owner(&dp, &address)?;
    let mut st: ScanState = read_json(&sp);
    if !st.address.eq_ignore_ascii_case(&address) || st.logs.high == 0 {
        // 초기 실행이거나 주소가 바뀐 경우 현재 끝 블록에서 90일 전까지 커서를 초기화한다.
        let floor = floor_block(&mut rpc, tip).await?;
        st = ScanState {
            address: address.clone(),
            floor,
            logs: Span {
                low: tip,
                high: tip,
            },
            eth: Span {
                low: tip,
                high: tip,
            },
        };
        write_json(sp.clone(), &st)?;
    }

    let token = chain.usdc_address;
    let decimals = chain.usdc_decimals;
    let mut chunk = initial_chunk(&chain);
    let mut added = 0usize;

    // 입금 기록 저장 후 커서를 전진시켜 중단 시 재스캔과 중복 키 제거로 무결성을 보장한다.
    let mut commit = |found: Vec<Deposit>, st: &ScanState| -> Result<(), String> {
        added += store_found(&dp, &address, found)?;
        write_json(sp.clone(), st)
    };

    // 신규 블록(앞 방향)을 먼저 끝낸 뒤 90일 백필을 진행하며, 로그와 ETH 스캔이 시간 예산을 번갈아 사용한다.
    for forward_only in [true, false] {
        loop {
            if started.elapsed() > TICK_BUDGET {
                break;
            }
            let mut moved = false;

            // 토큰 로그 한 청크.
            let next = if st.logs.high < tip {
                Some((st.logs.high + 1, tip.min(st.logs.high + chunk), true))
            } else if !forward_only && st.logs.low > st.floor {
                Some((
                    st.floor.max(st.logs.low.saturating_sub(chunk)) + 1,
                    st.logs.low,
                    false,
                ))
            } else {
                None
            };
            if let Some((from, to, forward)) = next {
                moved = true;
                // None이면 백오프 또는 청크 축소 후 다음 루프에서 재시도한다.
                let found: Option<Vec<Deposit>> = match rpc.logs(token, from, to).await {
                    Err(e) if rpc.back_off(&e).await => None,
                    Err(e) if is_range_error(&e) && chunk > 1 => {
                        chunk = (chunk / 2).max(1);
                        None
                    }
                    Err(e) => return Err(crate::settings::redact_urls(&e)),
                    Ok(logs) => {
                        let mut found = Vec::new();
                        let mut ok = true;
                        for log in &logs {
                            let Some(bn) = log.block_number else { continue };
                            let ts = match log.block_timestamp {
                                Some(t) => t,
                                // 조회한 블록 시각은 Rpc에 캐시된다.
                                None => match rpc.block_ts(bn).await {
                                    Ok(t) => t,
                                    Err(e) if rpc.back_off(&e).await => {
                                        ok = false;
                                        break;
                                    }
                                    Err(e) => return Err(crate::settings::redact_urls(&e)),
                                },
                            };
                            if let Some(d) = deposit_from_log(log, me, decimals, ts) {
                                found.push(d);
                            }
                        }
                        ok.then_some(found)
                    }
                };
                if let Some(found) = found {
                    if forward {
                        st.logs.high = to;
                    } else {
                        st.logs.low = from - 1;
                    }
                    commit(found, &st)?;
                }
            }

            // ETH 이분 탐색 한 창.
            let next = if st.eth.high < tip {
                Some((st.eth.high, tip.min(st.eth.high + ETH_WINDOW), true))
            } else if !forward_only && st.eth.low > st.floor {
                Some((
                    st.floor.max(st.eth.low.saturating_sub(ETH_WINDOW)),
                    st.eth.low,
                    false,
                ))
            } else {
                None
            };
            if let Some((a, b, forward)) = next {
                moved = true;
                let res = async {
                    let sa = rpc.state(a).await?;
                    let sb = rpc.state(b).await?;
                    eth_deposits_between(&mut rpc, a, sa, b, sb).await
                }
                .await;
                match res {
                    Ok(found) => {
                        if forward {
                            st.eth.high = b;
                        } else {
                            st.eth.low = a;
                        }
                        commit(found, &st)?;
                    }
                    Err(e) if rpc.back_off(&e).await => {}
                    Err(e) => return Err(crate::settings::redact_urls(&e)),
                }
            }

            if !moved {
                break;
            }
        }
    }

    let eth_done = st.eth.low <= st.floor && st.eth.high >= tip;
    Ok(TickResult {
        added,
        caught_up: st.logs.low <= st.floor && st.logs.high >= tip && eth_done,
    })
}

/// 백그라운드 입금 스캔 루프를 시작한다(백필 중 2초, 완료 후 60초 주기).
pub(crate) fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tauri::Emitter;
        let mut fails = 0u32;
        loop {
            let wait = match scan_once().await {
                Ok(r) => {
                    fails = 0;
                    if r.added > 0 {
                        let _ = app.emit("deposits-changed", r.added);
                    }
                    if r.caught_up {
                        Duration::from_secs(60)
                    } else {
                        Duration::from_secs(2)
                    }
                }
                Err(e) => {
                    // 네트워크·RPC 오류 시 1·2·4·8·10분 지수 백오프.
                    fails = fails.saturating_add(1);
                    eprintln!("[deposits] {}", crate::settings::redact_urls(&e));
                    Duration::from_secs(60 * [1, 2, 4, 8, 10][(fails as usize - 1).min(4)])
                }
            };
            tokio::time::sleep(wait).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::{address, Bytes, LogData};

    fn me() -> Address {
        address!("0x1111111111111111111111111111111111111111")
    }
    fn other() -> Address {
        address!("0x2222222222222222222222222222222222222222")
    }

    fn transfer_log(from: Address, to: Address, value: u64, tx: u8, idx: u64) -> Log {
        let inner = alloy::primitives::Log {
            address: crate::chain::BASE_MAINNET.usdc_address,
            data: LogData::new_unchecked(
                vec![TRANSFER_TOPIC, from.into_word(), to.into_word()],
                Bytes::from(U256::from(value).to_be_bytes::<32>().to_vec()),
            ),
        };
        Log {
            inner,
            block_number: Some(10),
            transaction_hash: Some(B256::repeat_byte(tx)),
            log_index: Some(idx),
            ..Default::default()
        }
    }

    // 본인 수신 Transfer만 변환하고 0 금액·자가 전송·타인 전송을 제외한다.
    #[test]
    fn log_to_deposit_filters_and_scales() {
        let d =
            deposit_from_log(&transfer_log(other(), me(), 1_500_000, 1, 0), me(), 6, 7).unwrap();
        assert_eq!(d.amount, "1.5");
        assert_eq!(d.from, other().to_checksum(None));
        assert_eq!(d.ts, 7);
        assert_eq!(d.block, 10);
        assert!(deposit_from_log(&transfer_log(other(), me(), 0, 3, 0), me(), 6, 0).is_none());
        assert!(deposit_from_log(&transfer_log(me(), me(), 5, 4, 0), me(), 6, 0).is_none());
        assert!(deposit_from_log(&transfer_log(other(), other(), 5, 5, 0), me(), 6, 0).is_none());
        // 동일 트랜잭션의 서로 다른 로그 인덱스는 별도 키를 갖는다.
        let a = deposit_from_log(&transfer_log(other(), me(), 5, 6, 0), me(), 6, 0).unwrap();
        let b = deposit_from_log(&transfer_log(other(), me(), 5, 6, 1), me(), 6, 0).unwrap();
        assert_ne!(a.key, b.key);
    }

    fn dep(key: &str, ts: u64) -> Deposit {
        Deposit {
            ts,
            token: "USDC".into(),
            from: String::new(),
            amount: "1".into(),
            tx: String::new(),
            block: ts,
            key: key.into(),
        }
    }

    // 중복 키 제거, 최신순 정렬, 대량 병합 보존을 검증한다.
    #[test]
    fn merge_dedupes_sorts_and_keeps_all() {
        let (list, n) = merge_deposits(
            vec![dep("a", 5)],
            vec![dep("a", 5), dep("b", 9), dep("c", 1)],
        );
        assert_eq!(n, 2);
        assert_eq!(
            list.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        let (again, n2) = merge_deposits(list.clone(), vec![dep("b", 9)]);
        assert_eq!(n2, 0);
        assert_eq!(again, list);
        let many: Vec<Deposit> = (0..6_000).map(|i| dep(&format!("k{i}"), i)).collect();
        let (all, n3) = merge_deposits(list, many);
        assert_eq!((all.len(), n3), (6_003, 6_000));
    }

    // 손상된 파일 덮어쓰기 거부 및 주소 전환 시 보관·복원·병합을 검증한다.
    #[test]
    fn store_found_refuses_broken_and_sets_aside_foreign() {
        let dir = std::env::temp_dir().join(format!("kura-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dp = dir.join("deposits-8453.json");
        assert_eq!(store_found(&dp, "0xMe", vec![dep("a", 1)]).unwrap(), 1);
        assert_eq!(
            store_found(&dp, "0xMe", vec![dep("a", 1), dep("b", 2)]).unwrap(),
            1
        );
        assert_eq!(policy::deposits_of(&dp, "0xme").len(), 2);

        std::fs::write(&dp, "{ 깨짐").unwrap();
        assert!(store_found(&dp, "0xMe", vec![dep("c", 3)]).is_err());
        assert_eq!(std::fs::read_to_string(&dp).unwrap(), "{ 깨짐");

        let foreign = policy::DepositLog {
            address: "0xOld".into(),
            items: vec![dep("old", 1)],
        };
        std::fs::write(&dp, serde_json::to_string(&foreign).unwrap()).unwrap();
        assert_eq!(store_found(&dp, "0xMe", vec![dep("c", 3)]).unwrap(), 1);
        assert_eq!(policy::deposits_of(&dp, "0xMe").len(), 1);
        let aside = dir.join("deposits-8453.0xold.json");
        assert_eq!(policy::deposits_of(&aside, "0xOld").len(), 1);

        // A→B→A→B 전환 시 기존 보관분 복원 및 병합 보존.
        assert_eq!(
            store_found(&dp, "0xOld", vec![dep("new-old", 4)]).unwrap(),
            1
        );
        let back: Vec<_> = policy::deposits_of(&dp, "0xOld")
            .into_iter()
            .map(|d| d.key)
            .collect();
        assert_eq!(back, ["new-old", "old"]);
        assert!(!aside.exists());
        let me_aside = dir.join("deposits-8453.0xme.json");
        assert_eq!(policy::deposits_of(&me_aside, "0xMe").len(), 1);
        std::fs::write(&aside, serde_json::to_string(&foreign).unwrap()).unwrap();
        assert_eq!(claim_owner(&dp, "0xMe").unwrap().len(), 1);
        let kept: Vec<_> = policy::deposits_of(&aside, "0xOld")
            .into_iter()
            .map(|d| d.key)
            .collect();
        assert_eq!(kept, ["new-old", "old"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn amounts_trim_trailing_zeros() {
        assert_eq!(fmt_amount(U256::from(2_000_000u64), 6), "2");
        assert_eq!(fmt_amount(U256::from(1u64), 6), "0.000001");
        assert_eq!(fmt_amount(U256::from(10u64).pow(U256::from(18)), 18), "1");
    }

    /// 테스트용 모의 체인(블록별 논스 변화, 직접 입금, 내부 입금, 지출).
    struct FakeChain {
        events: HashMap<u64, (u64, Vec<DirectIn>, u64, u64)>,
        calls: usize,
    }

    impl FakeChain {
        fn at(&self, n: u64) -> (U256, u64) {
            let mut bal: i128 = 1_000_000;
            let mut nonce = 0;
            for (b, (dn, direct, internal, spent)) in &self.events {
                if *b <= n {
                    nonce += dn;
                    bal += direct
                        .iter()
                        .map(|d| d.value.to::<u64>() as i128)
                        .sum::<i128>();
                    bal += *internal as i128;
                    bal -= *spent as i128;
                }
            }
            (U256::from(bal as u128), nonce)
        }
    }

    impl EthView for FakeChain {
        async fn state(&mut self, n: u64) -> Result<(U256, u64), String> {
            self.calls += 1;
            Ok(self.at(n))
        }
        async fn direct_in(&mut self, n: u64) -> Result<(u64, Vec<DirectIn>), String> {
            self.calls += 1;
            Ok((
                n * 2,
                self.events.get(&n).map(|e| e.1.clone()).unwrap_or_default(),
            ))
        }
    }

    fn din(tx: &str, v: u64) -> DirectIn {
        DirectIn {
            tx: tx.into(),
            from: other(),
            value: U256::from(v),
        }
    }

    // ETH 이분 탐색이 직접·내부 입금을 찾고 지출을 제외하는지 검증한다.
    #[tokio::test]
    async fn eth_bisection_finds_direct_internal_and_ignores_spends() {
        let mut events = HashMap::new();
        events.insert(100, (0, vec![din("0xaa", 500)], 0, 0));
        events.insert(250, (1, vec![], 0, 300));
        events.insert(400, (0, vec![din("0xbb", 300)], 0, 0));
        events.insert(777, (0, vec![], 42, 0));
        let mut fake = FakeChain { events, calls: 0 };
        let (sa, sb) = (fake.at(0), fake.at(1000));
        let mut got = eth_deposits_between(&mut fake, 0, sa, 1000, sb)
            .await
            .unwrap();
        got.sort_by_key(|d| d.block);
        let summary: Vec<_> = got
            .iter()
            .map(|d| (d.block, d.tx.as_str(), d.amount.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                (100, "0xaa", "0.0000000000000005"),
                (400, "0xbb", "0.0000000000000003"),
                (777, "", "0.000000000000000042"),
            ]
        );
        assert_eq!(got[0].ts, 200);
        assert!(got[2].from.is_empty());
    }

    // 지출과 입금이 상쇄돼 양 끝 잔액이 같아도 논스가 다르면 입금을 탐지한다.
    #[tokio::test]
    async fn eth_bisection_sees_deposit_hidden_by_equal_spend() {
        let mut events = HashMap::new();
        events.insert(250, (1, vec![], 0, 300));
        events.insert(400, (0, vec![din("0xcc", 300)], 0, 0));
        let mut fake = FakeChain { events, calls: 0 };
        let (sa, sb) = (fake.at(0), fake.at(1000));
        assert_eq!(sa.0, sb.0);
        let got = eth_deposits_between(&mut fake, 0, sa, 1000, sb)
            .await
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].tx, "0xcc");
    }

    // 변화 없는 구간은 추가 RPC 조회 없이 즉시 건너뛴다.
    #[tokio::test]
    async fn eth_bisection_skips_quiet_span_cheaply() {
        let mut fake = FakeChain {
            events: HashMap::new(),
            calls: 0,
        };
        let s = fake.at(0);
        let got = eth_deposits_between(&mut fake, 0, s, 43_200, s)
            .await
            .unwrap();
        assert!(got.is_empty());
        assert_eq!(fake.calls, 0);
    }

    async fn live(url: &str, me: Address) -> Rpc<impl Provider> {
        Rpc {
            provider: ProviderBuilder::new().connect(url).await.unwrap(),
            me,
            chain_id: 0,
            gap: CALL_GAP,
            calm: 0,
            last_call: None,
            block_ts: HashMap::new(),
            states: HashMap::new(),
        }
    }

    /// Base 메인넷 실데이터 대조 테스트(네트워크 필요, `cargo test deposits_live -- --ignored`).
    #[tokio::test]
    #[ignore]
    async fn deposits_live_matches_real_chains() {
        // 논스 변화 없는 주소의 단일 직접 ETH 입금.
        let quiet = address!("0x3e578d1b67ed1cca5e827db5aaf8fb4b1c39c7f3");
        let mut r = live("https://mainnet.base.org", quiet).await;
        let (a, b) = (51_770_619 - 2_000, 51_770_619 + 2_000);
        let (sa, sb) = (r.state(a).await.unwrap(), r.state(b).await.unwrap());
        let got = eth_deposits_between(&mut r, a, sa, b, sb).await.unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].block, 51_770_619);
        assert_eq!(
            got[0].tx,
            "0x7c69a26bd0e1eec16ee0173b7308aa65d0618660116d38eed1422b7cc5df5e45"
        );
        assert_eq!(got[0].amount, "0.0220587");

        // 입금 후 다수 출금이 섞인 주소의 직접 ETH 입금.
        let busy = address!("0x61c1f53ff754a437ce3fd2153ad5faa28dca4f96");
        let mut r = live("https://mainnet.base.org", busy).await;
        let (a, b) = (51_770_620 - 2_000, 51_770_620 + 2_000);
        let (sa, sb) = (r.state(a).await.unwrap(), r.state(b).await.unwrap());
        assert_ne!(sa.1, sb.1);
        let got = eth_deposits_between(&mut r, a, sa, b, sb).await.unwrap();
        let hit: Vec<_> = got.iter().filter(|d| d.block == 51_770_620).collect();
        assert_eq!(hit.len(), 1, "{got:?}");
        assert_eq!(
            hit[0].tx,
            "0xb420222f559c9639fdd19ad1accf7a118b99af18871df234b7fa1e60a151fbaa"
        );
        assert_eq!(hit[0].amount, "0.00057697247943057");
    }

    /// `scan_with` 종단 간 라이브 테스트(임시 HOME 사용, `cargo test deposits_scan_live -- --ignored --test-threads=1`).
    #[tokio::test]
    #[ignore]
    async fn deposits_scan_live_end_to_end() {
        let home = std::env::temp_dir().join(format!("kura-dep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        assert!(jigap_dir().unwrap().starts_with(&home));

        use crate::chain::BASE_MAINNET;
        let cases = [
            (
                BASE_MAINNET,
                "0x3e578d1b67ed1cca5e827db5aaf8fb4b1c39c7f3",
                "0x7c69a26b",
                "0.0220587",
                "ETH",
            ),
        ];
        for (chain, addr, tx, amount, token) in cases {
            let dp = deposits_path(chain.chain_id, 0).unwrap();
            let find = || -> Option<Deposit> {
                policy::deposits_of(&dp, addr)
                    .into_iter()
                    .find(|d| d.tx.starts_with(tx))
            };
            let mut ticks = 0;
            while find().is_none() {
                ticks += 1;
                assert!(ticks <= 40, "{} 에서 {tx} 를 못 찾았다", chain.chain_id);
                let r = with_pinned_chain(
                    chain.chain_id,
                    scan_with(chain, 0, addr.into(), chain.default_rpc.into()),
                )
                .await;
                eprintln!("[{}] tick {ticks}: {r:?}", chain.chain_id);
            }
            let d = find().unwrap();
            assert_eq!((d.amount.as_str(), d.token.as_str()), (amount, token));
            let sp = scan_path(chain.chain_id, 0).unwrap();
            let mut st: ScanState = read_json(&sp);
            eprintln!(
                "[{}] floor {} logs {:?} eth {:?}",
                chain.chain_id, st.floor, st.logs, st.eth
            );
            assert!(st.floor < d.block);
            // 커서를 되감아 재스캔해도 중복 기록되지 않는지 확인한다.
            let before = policy::deposits_of(&dp, addr).len();
            st.logs.low = st.logs.low.max(d.block + 5);
            st.eth.low = st.eth.low.max(d.block + 5);
            write_json(sp.clone(), &st).unwrap();
            for n in 1..=6 {
                let r = with_pinned_chain(
                    chain.chain_id,
                    scan_with(chain, 0, addr.into(), chain.default_rpc.into()),
                )
                .await;
                let again: ScanState = read_json(&sp);
                eprintln!(
                    "[{}] rerun {n}: {r:?} logs {:?} eth {:?}",
                    chain.chain_id, again.logs, again.eth
                );
                if again.logs.low < d.block && again.eth.low < d.block {
                    break;
                }
                assert!(n < 6, "되감은 구간을 다시 안 봤다");
            }
            let after = policy::deposits_of(&dp, addr);
            assert!(
                after.iter().filter(|d| d.tx.starts_with(tx)).count() == 1,
                "같은 입금이 두 번 적혔다"
            );
            assert_eq!(after.len(), before);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn range_errors_are_recognized() {
        assert!(is_range_error("eth_getLogs is limited to a 2,000 range"));
        assert!(is_range_error("requested range too large"));
        assert!(!is_range_error("connection refused"));
        assert!(!is_range_error("rate limit exceeded"));
        assert!(is_rate_limited(
            r#"HTTP error 429 with body: {"jsonrpc":"2.0","id":10,"error":{"code":-32005,"message":"rate limit exceeded"}}"#
        ));
        assert!(!is_rate_limited("requested range too large"));
    }
}
