// 워커 실행 결과를 실행 기록으로 옮기고 링 버퍼에 남긴다.
// 결제 여부가 불명한 결과는 성공이나 실패로 단정하지 않고 `uncertain`으로 남겨 자동 재결제를 막는다.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::ResolvedTarget;
use crate::fetch::FetchedBody;
use crate::flow::{self, SubmitMark, X402Options, X402Outcome, X402Result, PAYMENT_UNKNOWN};
use crate::policy::worker::{
    append_worker_run_with_notify_in, evaluate_change_and_notify, is_unsettled_run,
    read_worker_runs_in, WorkerRule, WorkerRunRecord, WorkerRunStart, WorkerRunStatus,
    WorkerRunTrigger, HEADLESS_BLOCKED_PREFIX, HEADLESS_PAUSED_LOCKED_PREFIX,
};
use crate::x402::SettlementEvidence;
use crate::{payment, tf, ts};

#[derive(Default)]
struct Mapped {
    status: Option<WorkerRunStatus>,
    http_status: Option<u16>,
    paid_usdc: Option<String>,
    quoted_usdc: Option<String>,
    settlement_tx: Option<String>,
    body_sha256: Option<String>,
    summary: String,
    detail: String,
}

fn body_sha256(body: &FetchedBody) -> String {
    let bytes: &[u8] = match &body.image {
        Some(image) => &image.data,
        None => body.text.as_bytes(),
    };
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn failed(detail: String) -> Mapped {
    Mapped {
        status: Some(WorkerRunStatus::Error),
        summary: ts!("실행하지 못했습니다.", "The run failed.").into(),
        detail,
        ..Mapped::default()
    }
}

#[cfg(test)]
pub(super) fn map_outcome_for_test(
    res: Result<X402Result, String>,
) -> (WorkerRunStatus, Option<String>, String) {
    let m = map_outcome(res);
    (
        m.status.unwrap_or(WorkerRunStatus::Error),
        m.body_sha256,
        m.detail,
    )
}

fn map_outcome(res: Result<X402Result, String>) -> Mapped {
    let outcome = match res {
        Ok(r) => r.outcome,
        Err(e) => return failed(e),
    };
    let unknown = outcome.payment_state() == PAYMENT_UNKNOWN;
    match outcome {
        X402Outcome::SkippedPrice {
            required_usdc,
            max_usdc,
            ..
        } => Mapped {
            status: Some(WorkerRunStatus::SkippedPrice),
            summary: tf!(
                "견적 {} USDC 가 상한 {} USDC 를 넘어 결제하지 않았습니다.",
                "Skipped: the quote {} USDC is over the {} USDC limit.",
                required_usdc,
                max_usdc
            ),
            quoted_usdc: Some(required_usdc),
            ..Mapped::default()
        },
        X402Outcome::NotPaid { http_status, body } => Mapped {
            status: Some(if (200..300).contains(&http_status) {
                WorkerRunStatus::Ok
            } else {
                WorkerRunStatus::Error
            }),
            http_status: Some(http_status),
            body_sha256: Some(body_sha256(&body)),
            summary: tf!(
                "결제 없이 응답을 받았습니다 (HTTP {}).",
                "Response received without payment (HTTP {}).",
                http_status
            ),
            ..Mapped::default()
        },
        X402Outcome::Cached {
            http_status, body, ..
        } => Mapped {
            status: Some(WorkerRunStatus::Ok),
            http_status: Some(http_status),
            body_sha256: Some(body_sha256(&body)),
            summary: ts!(
                "저장된 응답을 다시 썼습니다 (결제 없음).",
                "Reused a saved response (no payment)."
            )
            .into(),
            ..Mapped::default()
        },
        X402Outcome::Paid {
            notice,
            http_status,
            evidence,
            amount,
            settlement_tx,
            body,
            ..
        } => {
            let ok = matches!(evidence, SettlementEvidence::Verified { .. })
                && (200..300).contains(&http_status);
            let status = if ok {
                WorkerRunStatus::Ok
            } else if unknown {
                WorkerRunStatus::Uncertain
            } else {
                WorkerRunStatus::Error
            };
            // 숨겨졌거나 잘린 본문은 정상 해시로 남기지 않아 변경 알림 오탐을 막는다.
            let clean_body = ok && !body.incomplete && !body.save_failed && notice.is_empty();
            Mapped {
                status: Some(status),
                http_status: Some(http_status),
                summary: match status {
                    WorkerRunStatus::Ok => tf!("{} USDC 를 결제했습니다.", "Paid {} USDC.", amount),
                    WorkerRunStatus::Uncertain => ts!(
                        "결제가 정산됐는지 확인하지 못했습니다. 다시 결제하지 말고 지갑 내역을 확인하십시오.",
                        "Couldn't confirm settlement. Do not pay again; check wallet history."
                    )
                    .into(),
                    _ => tf!(
                        "결제했지만 서버가 HTTP {} 로 응답했습니다.",
                        "Paid, but the server answered HTTP {}.",
                        http_status
                    ),
                },
                body_sha256: clean_body.then(|| body_sha256(&body)),
                paid_usdc: Some(amount.clone()),
                quoted_usdc: Some(amount),
                settlement_tx: (!settlement_tx.is_empty()).then_some(settlement_tx),
                detail: notice,
            }
        }
        X402Outcome::PaidNoContent { notice, .. } => Mapped {
            status: Some(WorkerRunStatus::Uncertain),
            summary: ts!(
                "서명을 보냈지만 응답을 받지 못했습니다. 다시 결제하지 말고 지갑 내역을 확인하십시오.",
                "The signature was sent but no response came back. Do not pay again; check wallet history."
            )
            .into(),
            detail: notice,
            ..Mapped::default()
        },
        X402Outcome::Declined { status, detail } => {
            let (run_status, summary) = if detail.starts_with(HEADLESS_PAUSED_LOCKED_PREFIX) {
                (
                    WorkerRunStatus::PausedLocked,
                    ts!(
                        "지갑이 잠겨 있거나 꺼져 있어 보류했습니다.",
                        "Held: the wallet is locked or not running."
                    ),
                )
            } else if detail.starts_with(HEADLESS_BLOCKED_PREFIX) {
                (
                    WorkerRunStatus::Blocked,
                    ts!(
                        "지갑 정책이 무인 결제를 허용하지 않아 결제하지 않았습니다.",
                        "Not paid: wallet policy doesn't allow this unattended payment."
                    ),
                )
            } else if status == "rejected" {
                (
                    WorkerRunStatus::Blocked,
                    ts!(
                        "사용자가 결제를 거부했습니다.",
                        "The user rejected the payment."
                    ),
                )
            } else {
                (
                    WorkerRunStatus::Error,
                    ts!("결제를 완료하지 못했습니다.", "The payment didn't complete."),
                )
            };
            Mapped {
                status: Some(run_status),
                summary: summary.into(),
                detail,
                ..Mapped::default()
            }
        }
    }
}

/// 확정한 대상과 선택지로 1회 실행하고 기록한다.
/// 운영 경로는 `execute_rule_in`만 쓰며, 이 함수는 선택지를 직접 검증하는 통합 테스트용이다.
pub async fn execute_target_in(
    dir: &Path,
    rule: &WorkerRule,
    trigger: WorkerRunTrigger,
    active_chain_id: u64,
    target: ResolvedTarget,
    opts: &X402Options,
) -> WorkerRunRecord {
    run_prepared(dir, rule, trigger, active_chain_id, Ok((target, opts.clone()))).await
}

pub(super) async fn run_prepared(
    dir: &Path,
    rule: &WorkerRule,
    trigger: WorkerRunTrigger,
    active_chain_id: u64,
    prepared: Result<(ResolvedTarget, X402Options), String>,
) -> WorkerRunRecord {
    let started_at = payment::now_secs();
    let run_id = payment::new_id();
    let mapped = if rule.chain_id != active_chain_id {
        failed(
            ts!(
                "규칙의 네트워크가 지금 지갑 네트워크와 달라 실행하지 않았습니다.",
                "This rule is for a different network than the wallet's, so it didn't run."
            )
            .into(),
        )
    } else {
        match prepared {
            Err(e) => failed(e),
            Ok((target, mut opts)) => {
                opts.submit_mark = Some(SubmitMark {
                    dir: dir.to_path_buf(),
                    start: WorkerRunStart {
                        run_id: run_id.clone(),
                        rule_id: rule.id.clone(),
                        rule_name: rule.name.clone(),
                        chain_id: rule.chain_id,
                        trigger,
                        notify: rule.notify,
                        started_at,
                        amount_usdc: String::new(),
                    },
                });
                let memo = if rule.memo.is_empty() {
                    &rule.name
                } else {
                    &rule.memo
                };
                let res =
                    flow::run_x402_with(&target.url, &target.request, Some(memo), None, &opts)
                        .await;
                map_outcome(res)
            }
        }
    };
    let status = mapped.status.unwrap_or(WorkerRunStatus::Error);
    let mut record = WorkerRunRecord {
        run_id,
        rule_id: rule.id.clone(),
        rule_name: rule.name.clone(),
        chain_id: rule.chain_id,
        trigger,
        started_at,
        finished_at: payment::now_secs(),
        status,
        http_status: mapped.http_status,
        paid_usdc: mapped.paid_usdc,
        quoted_usdc: mapped.quoted_usdc,
        settlement_tx: mapped.settlement_tx,
        body_sha256: mapped.body_sha256,
        changed: false,
        should_notify: false,
        summary: mapped.summary,
        detail: mapped.detail,
    };
    if is_unsettled_run(&record)
        && read_worker_runs_in(dir).is_ok_and(|f| f.halts_after_rule(rule))
    {
        record.summary.push(' ');
        record.summary.push_str(ts!(
            "같은 일이 이어져 이 규칙의 예약 실행을 멈췄습니다.",
            "This happened again, so scheduled runs of this rule have stopped."
        ));
    }
    match append_worker_run_with_notify_in(dir, Some(rule.notify), record.clone()) {
        Ok(saved) => saved.runs.into_iter().next().unwrap_or(record),
        Err(e) => {
            eprintln!("[kura worker] 실행 기록을 저장하지 못했습니다: {e}");
            let (changed, should_notify) = evaluate_change_and_notify(
                rule.notify,
                record.status,
                record.body_sha256.as_deref(),
                None,
                None,
            );
            WorkerRunRecord {
                changed,
                should_notify,
                ..record
            }
        }
    }
}
