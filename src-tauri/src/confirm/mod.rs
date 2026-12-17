// 내역과 장부를 따로 저장하므로 미지출 확정 후에도 환급 여부를 다시 확인한다.

mod authorization;
mod scan;

use alloy::primitives::{Address, B256};
use alloy::providers::{Provider, ProviderBuilder};
use scan::ScanCache;
use std::time::Duration;

use crate::chain::{chain_by_id, with_pinned_chain};
use crate::finance::FINANCE_GATE;
use crate::history::HistoryEntry;
use crate::settings::effective_rpc;
use crate::store::now_secs;

/// 한 번에 확인할 미확정 내역 수.
const MAX_PER_TICK: usize = 12;

/// 폴링마다 조회 시작 오프셋을 전진시킨다.
fn next_offset(len: usize) -> usize {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tick = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let batches = len.div_ceil(MAX_PER_TICK).max(1);
    // 한 바퀴마다 첫 항목을 바꿔 로그 조회 예산이 특정 항목에만 쓰이지 않게 한다.
    (tick % batches) * MAX_PER_TICK + tick / batches
}

/// `list`를 `offset`부터 순환해 최대 `n`건을 추출한다.
fn rotate_take<T>(mut list: Vec<T>, offset: usize, n: usize) -> Vec<T> {
    if list.is_empty() {
        return list;
    }
    let k = offset % list.len();
    list.rotate_left(k);
    list.truncate(n);
    list
}
/// 결말을 조회할 최대 과거 범위(초).
const LOOKBACK_SECS: u64 = 7 * 86_400;
/// 전송 직후 채굴 대기 유예 시간(초).
const MINE_GRACE_SECS: u64 = 15;
/// x402 서명 유효 시간(모든 서명에 고정 적용).
const SIGN_VALID_SECS: u64 = crate::x402::DEFAULT_VALID_SECS;
/// 유효 시간 만료 후 RPC 지연 오판을 막기 위한 추가 여유 시간(초).
const SIGN_EXPIRY_MARGIN_SECS: u64 = 300;
/// 단일 RPC 호출 타임아웃.
const CALL_WAIT: Duration = Duration::from_secs(10);

/// 온체인에 질의할 대상.
#[derive(Debug, PartialEq)]
enum Ask {
    /// 트랜잭션 해시로 영수증 조회.
    Receipt(B256),
    /// 유효 시간 만료 후 x402 nonce의 `authorizationState` 조회.
    AuthUsed(B256),
}

/// 온체인에서 확정한 거래 결말.
#[derive(Debug, PartialEq, Clone)]
pub(crate) enum Verdict {
    /// 채굴 및 실행 성공.
    Mined,
    /// 채굴됐으나 revert(가스비 외 토큰 미지출).
    Reverted,
    /// x402 인가가 온체인 정산에 사용됨.
    AuthUsed {
        tx: Option<String>,
    },
    AuthCanceled,
    /// x402 인가가 유효 시간 내 미사용으로 만료됨.
    AuthExpired,
}

/// 내역 항목에 대해 온체인 질의가 필요하면 `Ask`를 반환한다.
fn ask_for(e: &HistoryEntry, now: u64) -> Option<Ask> {
    if e.checked || e.ts > now || now - e.ts > LOOKBACK_SECS {
        return None;
    }
    match e.status.as_str() {
        "sent" | "unknown" if now - e.ts >= MINE_GRACE_SECS => {
            e.detail.parse().ok().map(Ask::Receipt)
        }
        // `settle_failed`·`settled`도 판매자 응답에만 의존하므로 만료 후 온체인 상태로 확정한다.
        "signed" | "settle_failed" | "settled"
            if now - e.ts > SIGN_VALID_SECS + SIGN_EXPIRY_MARGIN_SECS =>
        {
            e.detail.parse().ok().map(Ask::AuthUsed)
        }
        _ => None,
    }
}

/// 결말을 내역 상태 문자열로 변환한다.
pub(crate) fn verdict_status(v: &Verdict) -> &'static str {
    match v {
        Verdict::Mined => "sent",
        Verdict::Reverted => "reverted",
        Verdict::AuthUsed { .. } => "settled",
        Verdict::AuthCanceled => "canceled",
        Verdict::AuthExpired => "expired",
    }
}

/// 결말을 내역 항목에 반영한다. `(변경 여부, 환불 필요 여부)`를 반환한다.
pub(crate) fn apply_verdict(e: &mut HistoryEntry, v: &Verdict) -> (bool, bool) {
    if e.checked {
        return (false, false);
    }
    let (from, refund): (&[&str], bool) = match v {
        Verdict::Mined => (&["sent", "unknown"], false),
        Verdict::Reverted => (&["sent", "unknown"], true),
        Verdict::AuthUsed { .. } => (&["signed", "settle_failed", "settled"], false),
        Verdict::AuthCanceled | Verdict::AuthExpired => {
            (&["signed", "settle_failed", "settled"], true)
        }
    };
    if !from.contains(&e.status.as_str()) {
        return (false, false);
    }
    e.status = verdict_status(v).into();
    e.checked = true;
    // 사용 로그에 해시가 없으면 판매자가 보고한 해시를 확정값으로 남기지 않는다.
    match v {
        Verdict::AuthUsed { tx: Some(tx) } => e.settle_tx.clone_from(tx),
        Verdict::AuthUsed { tx: None } | Verdict::AuthExpired | Verdict::AuthCanceled => {
            e.settle_tx.clear()
        }
        _ => {}
    }
    (true, refund)
}

/// 예약일이 기록되지 않은 구 내역의 환불 대상 UTC 일을 보수적으로 추정한다.
/// 기록 시각이 오늘이고 자정 직후 5분 이내가 아닐 때만 예약일과 동일하다고 본다.
fn refund_day(ts: u64, now: u64) -> Option<u64> {
    let day = ts / 86_400;
    (day == now / 86_400 && ts.saturating_sub(300) / 86_400 == day).then_some(day)
}

/// 서명 만료를 확정할 수 있는 최소 온체인 블록 시각(로컬 시계 오차와 RPC 지연 방지).
fn auth_deadline(e: &HistoryEntry) -> u64 {
    e.ts + SIGN_VALID_SECS + SIGN_EXPIRY_MARGIN_SECS
}

/// 블록 시각이 서명 만료 판정 기준을 넘겼는지 확인한다.
fn auth_settled_by(block_ts: u64, e: &HistoryEntry) -> bool {
    block_ts > auth_deadline(e)
}

/// 활성 체인의 모든 계정 내역에서 미확정 거래를 확인하고 환불을 처리한다.
async fn tick(cache: &mut ScanCache) -> Result<usize, String> {
    cache.prune(now_secs());
    if FINANCE_GATE.seal_blocked() || crate::wallet::needs_setup() {
        return Ok(0);
    }
    let chain = crate::chain::active_chain();
    let url = effective_rpc(chain)?;
    with_pinned_chain(chain.chain_id, tick_with(chain.chain_id, url, cache)).await
}

fn receipt_verdict(expected: B256, received: B256, success: bool) -> Option<Verdict> {
    (expected == received).then_some(if success {
        Verdict::Mined
    } else {
        Verdict::Reverted
    })
}

struct Job {
    index: u32,
    owner: Address,
    entry: HistoryEntry,
    ask: Ask,
}

async fn tick_with(chain_id: u64, url: String, cache: &mut ScanCache) -> Result<usize, String> {
    let epoch = FINANCE_GATE.policy_epoch();
    let changed = || FINANCE_GATE.seal_blocked() || FINANCE_GATE.policy_epoch() != epoch;
    let now = now_secs();
    let wallet = crate::wallet::read_encrypted()?;
    let root_owner = crate::wallet::identity::root_owner_from_encrypted(&wallet)?;
    let accounts = wallet.accounts();
    let mut jobs: Vec<Job> = Vec::new();
    for a in &accounts {
        let Ok(owner) = a.address.parse::<Address>() else {
            continue;
        };
        for e in crate::history::read_account_history(a.index) {
            if !crate::policy::history_owned_by(&e, &a.address) {
                continue;
            }
            if let Some(ask) = ask_for(&e, now) {
                jobs.push(Job {
                    index: a.index,
                    owner,
                    entry: e,
                    ask,
                });
            }
        }
    }
    // 전체 후보를 수집한 뒤 매 회차 시작 위치를 회전해 앞쪽 미확정 항목이 뒤쪽 확인을 막지 않게 한다.
    let offset = next_offset(jobs.len());
    let jobs = rotate_take(jobs, offset, MAX_PER_TICK);
    // RPC 없이 장부 기반으로 환불 가능한 확정 항목을 먼저 처리한다.
    let refunded = refund_pass(&root_owner, &accounts, now).await;
    if jobs.is_empty() || changed() {
        return Ok(refunded);
    }
    let provider = ProviderBuilder::new()
        .connect(&url)
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    // RPC 체인 ID를 검증해 타 체인 데이터로 내역이 갱신되는 것을 막는다.
    if changed() {
        return Ok(refunded);
    }
    let got = tokio::time::timeout(CALL_WAIT, provider.get_chain_id())
        .await
        .map_err(|_| "RPC 시간 초과".to_string())?
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    if chain_by_id(got).map(|c| c.chain_id) != Some(chain_id) {
        return Err(format!("RPC 체인 {got} ≠ {chain_id}"));
    }
    if changed() {
        return Ok(refunded);
    }
    let usdc = crate::chain::active_chain().usdc_address;
    // 인가 상태는 시각을 읽은 동일 블록에 고정해 조회한다.
    let head = if jobs.iter().any(|j| matches!(j.ask, Ask::AuthUsed(_))) {
        authorization::latest_block(&provider).await
    } else {
        None
    };
    let mut budget = cache.budget(chain_id, &url);
    budget.policy_epoch = Some(epoch);
    let mut fixed = 0usize;
    for job in jobs {
        if changed() {
            return Ok(refunded + fixed);
        }
        let verdict = match job.ask {
            Ask::Receipt(hash) => {
                match tokio::time::timeout(CALL_WAIT, provider.get_transaction_receipt(hash)).await
                {
                    Ok(Ok(Some(r))) => {
                        let Some(v) = receipt_verdict(hash, r.transaction_hash, r.status()) else {
                            continue;
                        };
                        v
                    }
                    Ok(Err(e)) => {
                        budget.note_error(&e.to_string());
                        continue;
                    }
                    _ => continue,
                }
            }
            Ask::AuthUsed(nonce) => {
                let Some(head) = head else { continue };
                let Some(verdict) = authorization::confirm(
                    &provider,
                    &mut budget,
                    usdc,
                    job.owner,
                    nonce,
                    head,
                    &job.entry,
                )
                .await
                else {
                    continue;
                };
                verdict
            }
        };
        // 환불은 아래 refund_pass에서 장부 기준 1회로 처리한다.
        if changed() || effective_rpc(crate::chain::active_chain())? != url {
            return Ok(refunded + fixed);
        }
        match crate::history::apply_confirmation(job.index, &job.entry, verdict) {
            Ok(true) => fixed += 1,
            Ok(false) => {}
            Err(e) => eprintln!("[confirm] {e}"),
        }
    }
    // 방금 확정한 항목의 환불을 즉시 반영한다.
    Ok(refunded + fixed + refund_pass(&root_owner, &accounts, now).await)
}

/// 내역 항목의 환불 중복 방지 키(고유 ID, 구 내역은 시각·상세 조합).
fn refund_key(e: &HistoryEntry) -> String {
    if e.id.is_empty() {
        format!("{}:{}", e.ts, e.detail)
    } else {
        e.id.clone()
    }
}

/// 미지출이 확정된 당일 내역이면 환불 대상 UTC 일을 반환한다.
fn refund_due(e: &HistoryEntry, now: u64) -> Option<u64> {
    (e.checked && matches!(e.status.as_str(), "reverted" | "expired" | "canceled"))
        .then(|| {
            // 예약일이 기록돼 있으면 해당 날이 오늘일 때만 환불한다.
            if e.reserved_day != 0 {
                (e.reserved_day == now / 86_400).then_some(e.reserved_day)
            } else {
                refund_day(e.ts, now)
            }
        })
        .flatten()
}

/// 미지출이 확정된 내역의 한도를 기록 키당 1회만 환불한다(`limits::refund_once`).
/// 내역 파일 쓰기와 분리해 부분 쓰기나 중단이 발생해도 누락·이중 환불을 방지한다.
async fn refund_pass(
    root_owner: &crate::policy::WalletOwner,
    accounts: &[crate::policy::Account],
    now: u64,
) -> usize {
    let mut n = 0;
    let epoch = FINANCE_GATE.policy_epoch();
    for a in accounts {
        for e in crate::history::read_account_history(a.index) {
            // 구버전 사용액은 당일 공통 한도에만 반영되어 소유자별 환불 대상이 아니다.
            let owner = e
                .spend_owner
                .as_deref()
                .and_then(|raw| crate::policy::WalletOwner::parse(raw).ok());
            if owner.as_ref() != Some(root_owner) {
                continue;
            }
            if e.from.is_empty() || !e.from.eq_ignore_ascii_case(&a.address) {
                continue;
            }
            let (Some(day), Some(value)) = (refund_due(&e, now), refund_value(&e)) else {
                continue;
            };
            if FINANCE_GATE.seal_blocked() {
                return n;
            }
            let reservation = crate::limits::ledger::Reservation {
                chain_id: crate::chain::active_chain().chain_id,
                owner: root_owner.clone(),
                is_usdc: e.token == "USDC",
                amount: value,
                day,
                id: refund_key(&e),
            };
            if crate::limits::refund_once(&reservation, Some(epoch)).await {
                n += 1;
            }
        }
    }
    n
}

fn refund_value(e: &HistoryEntry) -> Option<alloy::primitives::U256> {
    if !matches!(e.token.as_str(), "ETH" | "USDC") {
        return None;
    }
    if e.token == "ETH" {
        crate::limits::parse_eth_nonneg(&e.amount).ok()
    } else {
        crate::limits::parse_usdc_nonneg(&e.amount, crate::chain::active_chain().usdc_decimals).ok()
    }
}

/// 30초 주기로 온체인 결말 확인 작업을 실행하고 변경 시 `history-changed` 이벤트를 발행한다.
pub(crate) fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tauri::Emitter;
        let mut cache = ScanCache::default();
        loop {
            match tick(&mut cache).await {
                Ok(n) if n > 0 => {
                    let _ = app.emit("history-changed", n);
                }
                Ok(_) => {}
                Err(e) => eprintln!("[confirm] {}", crate::settings::redact_urls(&e)),
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

#[cfg(test)]
mod tests;
