// 거래 내역 온체인 결말 확인 및 1회 한도 환불.
//
// 미확정 내역(`sent`·`unknown`의 영수증, `signed`·`settle_failed`·`settled`의 EIP-3009 인가 상태)을
// 사용자 설정 RPC(체인 ID 검증 포함)로 직접 조회해 상태를 확정한다.
// 미지출이 확정된 당일 거래(`reverted`·`expired`)의 한도 환불은 내역 쓰기와 분리해
// 장부에서 기록 키당 1회만 적용한다(`refund_pass` → `limits::refund_once`).

use alloy::primitives::{Address, B256};
use alloy::providers::{Provider, ProviderBuilder};
use std::time::Duration;

use crate::chain::{chain_by_id, with_pinned_chain, IEIP3009};
use crate::history::HistoryEntry;
use crate::settings::effective_rpc;
use crate::store::now_secs;

/// 1회 폴링당 최대 RPC 조회 건수.
const MAX_PER_TICK: usize = 12;

/// 폴링마다 조회 시작 오프셋을 전진시킨다.
fn next_offset() -> usize {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    N.fetch_add(MAX_PER_TICK, std::sync::atomic::Ordering::Relaxed)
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
#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Verdict {
    /// 채굴 및 실행 성공.
    Mined,
    /// 채굴됐으나 revert(가스비 외 토큰 미지출).
    Reverted,
    /// x402 인가가 온체인 정산에 사용됨.
    AuthUsed,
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
pub(crate) fn verdict_status(v: Verdict) -> &'static str {
    match v {
        Verdict::Mined => "sent",
        Verdict::Reverted => "reverted",
        Verdict::AuthUsed => "settled",
        Verdict::AuthExpired => "expired",
    }
}

/// 결말을 내역 항목에 반영한다. `(변경 여부, 환불 필요 여부)`를 반환한다.
pub(crate) fn apply_verdict(e: &mut HistoryEntry, v: Verdict) -> (bool, bool) {
    if e.checked {
        return (false, false);
    }
    let (from, refund): (&[&str], bool) = match v {
        Verdict::Mined => (&["sent", "unknown"], false),
        Verdict::Reverted => (&["sent", "unknown"], true),
        Verdict::AuthUsed => (&["signed", "settle_failed", "settled"], false),
        Verdict::AuthExpired => (&["signed", "settle_failed", "settled"], true),
    };
    if !from.contains(&e.status.as_str()) {
        return (false, false);
    }
    e.status = verdict_status(v).into();
    e.checked = true;
    // 온체인 미사용으로 확정된 서명의 외부 정산 해시는 제거한다.
    if v == Verdict::AuthExpired {
        e.settle_tx.clear();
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

/// 최신 블록 번호와 타임스탬프를 조회한다(Base OP 예치 tx 호환을 위해 원시 JSON 사용).
async fn latest_block<P: Provider>(provider: &P) -> Option<(u64, u64)> {
    let v: serde_json::Value = tokio::time::timeout(
        CALL_WAIT,
        provider.raw_request("eth_getBlockByNumber".into(), ("latest", false)),
    )
    .await
    .ok()?
    .ok()?;
    let hex = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .and_then(|x| u64::from_str_radix(x.trim_start_matches("0x"), 16).ok())
    };
    Some((hex("number")?, hex("timestamp")?))
}

/// 활성 체인의 모든 계정 내역에서 미확정 거래를 확인하고 환불을 처리한다.
pub(crate) async fn tick() -> Result<usize, String> {
    if crate::wallet::needs_setup() {
        return Ok(0);
    }
    let chain = crate::chain::active_chain();
    let url = effective_rpc();
    with_pinned_chain(chain.chain_id, tick_with(chain.chain_id, url)).await
}

struct Job {
    index: u32,
    owner: Address,
    entry: HistoryEntry,
    ask: Ask,
}

async fn tick_with(chain_id: u64, url: String) -> Result<usize, String> {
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
    let jobs = rotate_take(jobs, next_offset(), MAX_PER_TICK);
    // RPC 없이 장부 기반으로 환불 가능한 확정 항목을 먼저 처리한다.
    let refunded = refund_pass(&root_owner, &accounts, now).await;
    if jobs.is_empty() {
        return Ok(refunded);
    }
    let provider = ProviderBuilder::new()
        .connect(&url)
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    // RPC 체인 ID를 검증해 타 체인 데이터로 내역이 갱신되는 것을 막는다.
    let got = tokio::time::timeout(CALL_WAIT, provider.get_chain_id())
        .await
        .map_err(|_| "RPC 시간 초과".to_string())?
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    if chain_by_id(got).map(|c| c.chain_id) != Some(chain_id) {
        return Err(format!("RPC 체인 {got} ≠ {chain_id}"));
    }
    let usdc = crate::chain::active_chain().usdc_address;
    // 인가 상태는 시각을 읽은 동일 블록에 고정해 조회한다.
    let head = if jobs.iter().any(|j| matches!(j.ask, Ask::AuthUsed(_))) {
        latest_block(&provider).await
    } else {
        None
    };
    let mut fixed = 0usize;
    for job in jobs {
        let verdict = match job.ask {
            Ask::Receipt(hash) => {
                match tokio::time::timeout(CALL_WAIT, provider.get_transaction_receipt(hash)).await
                {
                    Ok(Ok(Some(r))) => {
                        if r.status() {
                            Verdict::Mined
                        } else {
                            Verdict::Reverted
                        }
                    }
                    _ => continue,
                }
            }
            Ask::AuthUsed(nonce) => {
                let Some((block, block_ts)) = head else {
                    continue; // 블록 시각 미확보 시 보류
                };
                if !auth_settled_by(block_ts, &job.entry) {
                    continue; // 체인 시각 기준 미만료
                }
                let c = IEIP3009::new(usdc, &provider);
                match tokio::time::timeout(
                    CALL_WAIT,
                    c.authorizationState(job.owner, nonce)
                        .call()
                        .block(alloy::eips::BlockId::number(block)),
                )
                .await
                {
                    Ok(Ok(true)) => Verdict::AuthUsed,
                    Ok(Ok(false)) => Verdict::AuthExpired,
                    _ => continue,
                }
            }
        };
        // 환불은 아래 refund_pass에서 장부 기준 1회로 처리한다.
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

/// 미지출 확정(`reverted`·`expired`) 당일 내역이면 환불 대상 UTC 일을 반환한다.
fn refund_due(e: &HistoryEntry, now: u64) -> Option<u64> {
    (e.checked && matches!(e.status.as_str(), "reverted" | "expired"))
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
            if crate::limits::refund_once(root_owner, &e.token, value, day, &refund_key(&e)).await {
                n += 1;
            }
        }
    }
    n
}

fn refund_value(e: &HistoryEntry) -> Option<alloy::primitives::U256> {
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
        loop {
            match tick().await {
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
