// 입금 스캔용 RPC 래퍼(호출 간격 학습·429 백오프·블록/로그 조회) 및 ETH 잔액·논스 이분 탐색.

use super::storage::{fmt_amount, TRANSFER_TOPIC};
use super::BACKFILL_SECS;
use crate::chain::ChainConfig;
use crate::policy::{self, Deposit};
use alloy::primitives::{Address, B256, U256};
use alloy::providers::Provider;
use alloy::rpc::types::{Filter, Log};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// RPC 호출 간 최소 대기 시간(429 시 체인별 지수 백오프, 20회 연속 성공 시 점진 축소).
pub(super) const CALL_GAP: Duration = Duration::from_millis(80);
const MAX_GAP: Duration = Duration::from_secs(2);
/// 체인 ID별 학습된 RPC 호출 간격(ms).
static PACE_MS: std::sync::LazyLock<std::sync::Mutex<HashMap<u64, u64>>> =
    std::sync::LazyLock::new(Default::default);

pub(super) fn learned_gap(chain_id: u64) -> Duration {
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
pub(super) fn is_rate_limited(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    e.contains("429") || e.contains("rate limit") || e.contains("too many requests")
}

/// RPC 오류가 `eth_getLogs` 블록 범위 초과인지 판별한다.
pub(super) fn is_range_error(e: &str) -> bool {
    // "limit"만 검사하면 rate limit과 혼동되므로 range·too large 기준으로 판별한다.
    let e = e.to_ascii_lowercase();
    (e.contains("range") && !e.contains("rate")) || e.contains("too large")
}

/// 체인별 초기 `eth_getLogs` 청크 크기(초과 오류 시 절반으로 축소).
pub(super) fn initial_chunk(chain: &ChainConfig) -> u64 {
    match chain.chain_id {
        policy::BASE_MAINNET_ID => 2_000,
        _ => 1_000,
    }
}

/// 단일 블록 내 본인 주소로의 성공한 직접 ETH 송금.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DirectIn {
    pub tx: String,
    pub from: Address,
    pub value: U256,
}

/// ETH 이분 탐색용 체인 조회 인터페이스.
pub(super) trait EthView {
    /// 블록 n 끝 시점의 (잔액, 논스).
    async fn state(&mut self, n: u64) -> Result<(U256, u64), String>;
    /// 블록 n의 타임스탬프와 성공한 직접 ETH 입금 목록.
    async fn direct_in(&mut self, n: u64) -> Result<(u64, Vec<DirectIn>), String>;
}

/// 구간 `(a, b]`의 ETH 입금을 이분 탐색으로 찾는다.
pub(super) async fn eth_deposits_between<V: EthView>(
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

/// 호출 간격 조절과 블록 시각·상태 캐시를 포함한 스캔용 RPC 래퍼.
pub(super) struct Rpc<P> {
    pub(super) provider: P,
    pub(super) me: Address,
    pub(super) chain_id: u64,
    pub(super) policy_epoch: u64,
    /// 현재 체인의 호출 간격과 연속 성공 횟수.
    pub(super) gap: Duration,
    pub(super) calm: u32,
    pub(super) last_call: Option<Instant>,
    pub(super) block_ts: HashMap<u64, u64>,
    /// 블록별 (잔액, 논스) 캐시.
    pub(super) states: HashMap<u64, (U256, u64)>,
}

impl<P: Provider> Rpc<P> {
    /// 속도 제한 오류 시 간격을 2배(최대 MAX_GAP)로 늘리고 대기한 뒤 true를 반환한다.
    pub(super) async fn back_off(&mut self, e: &str) -> bool {
        if !is_rate_limited(e) {
            return false;
        }
        self.gap = (self.gap * 2).min(MAX_GAP);
        self.calm = 0;
        remember_gap(self.chain_id, self.gap);
        tokio::time::sleep(Duration::from_secs(2)).await;
        true
    }

    pub(super) async fn pace(&mut self) -> Result<(), String> {
        super::check_scan(self.policy_epoch)?;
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
        super::check_scan(self.policy_epoch)
    }

    async fn block_json(&mut self, n: u64, full: bool) -> Result<serde_json::Value, String> {
        self.pace().await?;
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

    pub(super) async fn block_ts(&mut self, n: u64) -> Result<u64, String> {
        if let Some(t) = self.block_ts.get(&n) {
            return Ok(*t);
        }
        let v = self.block_json(n, false).await?;
        v.get("timestamp")
            .and_then(hex_u64)
            .ok_or_else(|| format!("블록 {n} 시각 없음"))
    }

    pub(super) async fn logs(
        &mut self,
        token: Address,
        from: u64,
        to: u64,
    ) -> Result<Vec<Log>, String> {
        self.pace().await?;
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

/// 영수증의 `transactionHash`가 요청 해시와 일치하는지 대조하고 성공 여부(`Ok(true)`/`Ok(false)`)를 반환한다.
pub(super) fn verify_eth_receipt(
    expected: B256,
    receipt: &serde_json::Value,
) -> Result<bool, String> {
    let got = receipt
        .get("transactionHash")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<B256>().ok())
        .ok_or_else(|| format!("거래 {expected} 영수증 해시 없음"))?;
    if got != expected {
        return Err(format!("거래 {expected} 영수증 해시 불일치"));
    }
    match receipt.get("status").and_then(hex_u64) {
        Some(1) => Ok(true),
        Some(_) => Ok(false),
        None => Err(format!("거래 {expected} 영수증 상태를 모름")),
    }
}

impl<P: Provider> EthView for Rpc<P> {
    async fn state(&mut self, n: u64) -> Result<(U256, u64), String> {
        if let Some(s) = self.states.get(&n) {
            return Ok(*s);
        }
        self.pace().await?;
        let bal = self
            .provider
            .get_balance(self.me)
            .block_id(n.into())
            .await
            .map_err(|e| e.to_string())?;
        self.pace().await?;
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
            let expected_hash: B256 = hash
                .parse()
                .map_err(|_| format!("블록 {n} 거래 해시가 올바르지 않음"))?;
            // 실패한 거래는 ETH가 이동하지 않으므로 영수증 해시와 상태로 걸러낸다.
            self.pace().await?;
            let r: serde_json::Value = self
                .provider
                .raw_request("eth_getTransactionReceipt".into(), (hash.clone(),))
                .await
                .map_err(|e| e.to_string())?;
            if !verify_eth_receipt(expected_hash, &r)? {
                continue;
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

/// 최근 10만 블록의 평균 간격으로 90일 전 하한 블록을 추정한다.
pub(super) async fn floor_block<P: Provider>(rpc: &mut Rpc<P>, tip: u64) -> Result<u64, String> {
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
