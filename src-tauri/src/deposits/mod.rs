// 온체인 입금 스캔 — 활성 체인·계정으로 수신된 USDC(Transfer 로그)와 ETH(잔액·논스 이분 탐색) 스캔 오케스트레이션.
//
// 외부 익스플로러 API 대신 설정된 RPC만 사용하며, 최근 90일 백필과 신규 블록 추적을 병행한다.
// 파일 저장·소유자 분리(`storage`)와 RPC 백오프·ETH 이분 탐색(`rpc`)은 하위 모듈에 둔다.

mod rpc;
mod storage;
#[cfg(test)]
mod tests;

pub(crate) use storage::read_deposits;

use crate::chain::{chain_by_id, with_pinned_chain, ChainConfig};
use crate::policy::Deposit;
use crate::settings::effective_rpc;
use crate::store::write_json;
use alloy::primitives::Address;
use alloy::providers::Provider;
use rpc::{
    eth_deposits_between, floor_block, initial_chunk, is_range_error, learned_gap, EthView, Rpc,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use storage::{
    claim_owner, deposit_from_log, deposits_path, read_json, scan_path, store_found, ScanState,
    Span,
};

/// 과거 백필 범위(90일, 초).
const BACKFILL_SECS: u64 = 90 * 24 * 60 * 60;
/// 재구성(reorg) 방지를 위해 최신 블록에서 제외할 확인 수.
const CONFIRMATIONS: u64 = 3;
/// ETH 이분 탐색 1회 최대 구간(Base 2초 블록 기준 약 1일).
const ETH_WINDOW: u64 = 43_200;
/// 1회 스캔 실행 시간 상한.
const TICK_BUDGET: Duration = Duration::from_secs(20);

/// 1회 스캔 결과.
#[derive(Default, Debug)]
pub(crate) struct TickResult {
    pub added: usize,
    /// 90일 백필과 최신 블록 추적을 모두 완료했는지 여부.
    pub caught_up: bool,
}

/// 활성 체인·계정으로 1회 입금 스캔을 실행한다(시작 시점의 체인·계정에 고정).
pub(crate) async fn scan_once() -> Result<TickResult, String> {
    if crate::finance::FINANCE_GATE.seal_blocked() || crate::wallet::needs_setup() {
        return Ok(TickResult {
            caught_up: true,
            ..Default::default()
        });
    }
    let policy_epoch = crate::finance::FINANCE_GATE.policy_epoch();
    let account = crate::wallet::active_account()?;
    let chain = crate::chain::active_chain();
    let url = effective_rpc(chain)?;
    check_scan(policy_epoch)?;
    with_pinned_chain(
        chain.chain_id,
        scan_with(chain, account.index, account.address, url, policy_epoch),
    )
    .await
}

fn check_scan(policy_epoch: u64) -> Result<(), String> {
    if crate::finance::FINANCE_GATE.seal_blocked()
        || crate::finance::FINANCE_GATE.policy_epoch() != policy_epoch
    {
        return Err(crate::seal::gate::BLOCKED.into());
    }
    Ok(())
}

async fn scan_with(
    chain: ChainConfig,
    index: u32,
    address: String,
    url: String,
    policy_epoch: u64,
) -> Result<TickResult, String> {
    check_scan(policy_epoch)?;
    let me: Address = address.parse().map_err(|e| format!("주소: {e}"))?;
    let provider = crate::rpc_pool::provider(&url, policy_epoch)
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    // RPC 체인 ID를 검증해 타 체인 입금이 현재 체인 기록에 섞이는 것을 막는다.
    check_scan(policy_epoch)?;
    let got = provider.get_chain_id().await.map_err(|e| {
        if crate::rpc_pool::is_fatal_transport_error(&e) {
            crate::rpc_pool::invalidate_url(&url, policy_epoch);
        }
        crate::settings::redact_urls(&e.to_string())
    })?;
    if chain_by_id(got).map(|c| c.chain_id) != Some(chain.chain_id) {
        return Err(format!("RPC 체인 {got} ≠ {}", chain.chain_id));
    }
    let mut rpc = Rpc {
        provider,
        me,
        chain_id: chain.chain_id,
        policy_epoch,
        gap: learned_gap(chain.chain_id),
        calm: 0,
        last_call: None,
        block_ts: HashMap::new(),
        states: HashMap::new(),
    };
    let started = Instant::now();
    let dp = deposits_path(chain.chain_id, index)?;
    let sp = scan_path(chain.chain_id, index)?;

    rpc.pace().await?;
    let head = rpc
        .provider
        .get_block_number()
        .await
        .map_err(|e| crate::settings::redact_urls(&e.to_string()))?;
    let tip = head.saturating_sub(CONFIRMATIONS);

    // 새 입금이 없어도 이전 주소의 기록을 분리하고 기존 보관분을 복원하도록 매 회차 소유자를 맞춘다.
    check_scan(policy_epoch)?;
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
        check_scan(policy_epoch)?;
        write_json(sp.clone(), &st)?;
    }

    let token = chain.usdc_address;
    let decimals = chain.usdc_decimals;
    let mut chunk = initial_chunk(&chain);
    let mut added = 0usize;

    // 입금 기록 저장 후 커서를 전진시켜 중단 시 재스캔과 중복 키 제거로 무결성을 보장한다.
    let mut commit = |found: Vec<Deposit>, st: &ScanState| -> Result<(), String> {
        check_scan(policy_epoch)?;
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
