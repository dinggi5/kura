// CLI 출력 포맷터와 JSON 직렬화 헬퍼.
// 주소 축약·금액 소수점 정리·상대 시간·상태 라벨·ERC-8004 요약 문자열을 제공한다.

use std::time::{SystemTime, UNIX_EPOCH};

use kura_mcp::erc8004::AgentTrust;
use kura_mcp::flow::X402Outcome;
use kura_mcp::i18n::Lang;
use kura_mcp::wallet::HistoryEntry;
use kura_mcp::x402::SettlementEvidence;
use kura_mcp::{tf, ts};

pub(crate) use crate::services::format_services;

/// 일반(non-JSON) CLI 출력 대상 스트림.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputStream {
    Stdout,
    Stderr,
}

/// ERC-8004 대조 결과를 한 줄 요약으로 포맷한다(안전 판정 없이 사실만 표시).
pub(crate) fn agent_line(a: &AgentTrust) -> String {
    if !a.registered {
        return tf!(
            "온체인에 없는 에이전트 번호입니다 (#{})",
            "No agent #{} exists on-chain",
            a.agent_id
        );
    }
    let w = match a.wallet_check.as_str() {
        "match" => ts!("등록 지갑 일치", "wallet matches"),
        "differs" => ts!("⚠ 등록 지갑과 다름", "⚠ differs from registered wallet"),
        "unset" => ts!("등록 지갑 없음", "no wallet on record"),
        _ => ts!("등록 지갑 모름", "wallet unknown"),
    };
    // 요청 URL이 없는 직접 송금에서는 도메인 대조 항목을 생략한다.
    if a.resource_domain.trim().is_empty() {
        return tf!("에이전트 #{} · {}", "Agent #{} · {}", a.agent_id, w);
    }
    let d = match a.domain_check.as_str() {
        "match" => ts!("기재 도메인 일치", "listed domain matches"),
        "differs" => ts!("⚠ 기재 도메인과 다름", "⚠ differs from listed domain"),
        _ => ts!("기재 도메인 모름", "listed domain unknown"),
    };
    tf!(
        "에이전트 #{} · {} · {}",
        "Agent #{} · {} · {}",
        a.agent_id,
        w,
        d
    )
}

pub(crate) fn x402_json(
    out: &X402Outcome,
    agent: Option<&AgentTrust>,
    agent_note: &str,
) -> serde_json::Value {
    let mut v = x402_outcome_json(out);
    if let Some(a) = agent {
        v["agent"] = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
    }
    if !agent_note.is_empty() {
        v["agent_lookup_note"] = serde_json::json!(agent_note);
    }
    v
}

pub(crate) fn x402_outcome_json(out: &X402Outcome) -> serde_json::Value {
    out.to_json()
}

pub(crate) fn print_json<T: serde::Serialize>(v: &T) -> Result<(), String> {
    let s = serde_json::to_string_pretty(v)
        .map_err(|e| tf!("출력을 직렬화하지 못했습니다: {e}", "Couldn't serialize the output: {e}"))?;
    println!("{s}");
    Ok(())
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 체인 ID에 대응하는 표시 라벨을 반환한다.
pub(crate) fn network_label_for(chain_id: u64) -> String {
    match chain_id {
        84_532 => ts!("Base Sepolia (테스트넷)", "Base Sepolia (testnet)").into(),
        8453 => ts!("Base 메인넷 · 실제 자금 ⚠️", "Base mainnet · real funds ⚠️").into(),
        id => tf!("체인 {id}", "chain {id}"),
    }
}

/// 내역 `status` 코드를 지정 언어 라벨로 변환한다(테스트 결정성을 위해 언어를 인자로 받음).
pub(crate) fn status_label(status: &str, lang: Lang) -> &str {
    let (ko, en) = match status {
        "sent" => ("보냄", "sent"),
        "blocked" => ("차단됨", "blocked"),
        "failed" => ("실패", "failed"),
        "signed" => ("정산 대기", "awaiting settlement"),
        "settled" => ("정산됨", "settled"),
        "settle_failed" => ("정산 미확인(실패 보고)", "unconfirmed (reported failed)"),
        "unknown" => ("확인 필요", "unconfirmed"),
        "received" => ("받음", "received"),
        "reverted" => ("되돌려짐", "reverted"),
        "canceled" => ("결제 취소 · 나가지 않음", "canceled · not paid"),
        "expired" => ("만료 · 나가지 않음", "expired · not paid"),
        // 미정의 상태 코드는 원문을 그대로 표시한다.
        other => return other,
    };
    match lang {
        Lang::Ko => ko,
        Lang::En => en,
    }
}

/// 사람 표시용 소수점 끝 0 제거(JSON 출력에는 raw 값 유지).
pub(crate) fn trim_zeros(s: &str) -> String {
    if !s.contains('.') {
        return s.to_string();
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() {
        "0".into()
    } else {
        t.to_string()
    }
}

/// 0x 주소·해시를 앞 6자·뒤 4자로 축약한다(비ASCII UTF-8 경계 안전).
pub(crate) fn shorten(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "-".into();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 12 {
        return s.to_string();
    }
    let head: String = chars[..6].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

/// `now - ts`를 상대 시간 문자열로 변환한다(테스트 결정성을 위해 언어를 인자로 받음).
pub(crate) fn rel_time(now: u64, ts: u64, lang: Lang) -> String {
    let d = now.saturating_sub(ts);
    match lang {
        Lang::Ko => {
            if d < 60 {
                "방금".into()
            } else if d < 3_600 {
                format!("{}분 전", d / 60)
            } else if d < 86_400 {
                format!("{}시간 전", d / 3_600)
            } else {
                format!("{}일 전", d / 86_400)
            }
        }
        Lang::En => {
            if d < 60 {
                "just now".into()
            } else if d < 3_600 {
                format!("{}m ago", d / 60)
            } else if d < 86_400 {
                format!("{}h ago", d / 3_600)
            } else {
                format!("{}d ago", d / 86_400)
            }
        }
    }
}

// 표준 출력이 파일로 향해도 정산 대기 중인 거래를 추적할 수 있어야 한다.
pub(crate) fn format_x402_notice(out: &X402Outcome, lang: Lang) -> String {
    let mut notice = out.notice(lang);
    if let X402Outcome::Paid {
        evidence: SettlementEvidence::Pending { tx },
        http_status,
        ..
    } = out
    {
        notice.push_str(&format!(" (HTTP {http_status})"));
        if !tx.is_empty() {
            notice.push_str(&format!("\n  tx  {tx}"));
        }
    }
    notice
}

/// x402 결과를 일반(non-JSON) CLI 출력 줄 목록으로 변환한다(테스트 결정성을 위해 언어를 인자로 받음).
/// `payment_state() == "unknown"`인 결과는 정산 실패로 단정하지 않고 재결제 금지 경고를 함께 표시한다.
pub(crate) fn format_x402_outcome(out: &X402Outcome, lang: Lang) -> Vec<(OutputStream, String)> {
    let mut lines = Vec::new();
    match out {
        X402Outcome::NotPaid { http_status, body } => {
            lines.push((
                OutputStream::Stdout,
                match lang {
                    Lang::Ko => format!("결제 불필요 (HTTP {http_status})\n"),
                    Lang::En => format!("No payment required (HTTP {http_status})\n"),
                },
            ));
            lines.push((OutputStream::Stdout, body.text.clone()));
        }
        X402Outcome::Declined { status, detail } => {
            let line = if status == "rejected" {
                match lang {
                    Lang::Ko => "✗ 사용자가 결제를 거부했습니다.".into(),
                    Lang::En => "✗ The user rejected the payment.".into(),
                }
            } else {
                let reason = if detail.is_empty() {
                    match lang {
                        Lang::Ko => "알 수 없는 오류",
                        Lang::En => "unknown error",
                    }
                } else {
                    detail.as_str()
                };
                match lang {
                    Lang::Ko => format!("✗ 결제하지 못했습니다: {reason}"),
                    Lang::En => format!("✗ Payment failed: {reason}"),
                }
            };
            lines.push((OutputStream::Stderr, line));
        }
        // 서명 전송 후 무응답(정산 여부 불명).
        X402Outcome::PaidNoContent { notice, .. } => {
            lines.push((
                OutputStream::Stderr,
                match lang {
                    Lang::Ko => "△ 결제가 정산됐는지 확인하지 못했습니다 — 정산됐을 수 있습니다. 다시 결제하지 말고 지갑 내역을 먼저 확인하십시오.".into(),
                    Lang::En => "△ Couldn't confirm whether the payment settled — it may have. Do not pay again; check wallet history first.".into(),
                },
            ));
            if !notice.is_empty() {
                lines.push((OutputStream::Stderr, notice.clone()));
            }
        }
        X402Outcome::Paid {
            evidence,
            http_status,
            amount,
            pay_to,
            resource,
            settlement,
            settlement_tx,
            settlement_explorer,
            body,
            ..
        } => {
            if matches!(evidence, SettlementEvidence::Verified { .. }) {
                lines.push((
                    OutputStream::Stdout,
                    match lang {
                        Lang::Ko => format!("✓ 결제 완료 — {amount} USDC → {}", shorten(pay_to)),
                        Lang::En => format!("✓ Paid — {amount} USDC → {}", shorten(pay_to)),
                    },
                ));
            } else if matches!(
                evidence,
                SettlementEvidence::Unverified | SettlementEvidence::Pending { .. }
            ) {
                lines.push((
                    OutputStream::Stdout,
                    match lang {
                        Lang::Ko => format!("응답 수신 (HTTP {http_status})"),
                        Lang::En => format!("Response received (HTTP {http_status})"),
                    },
                ));
            } else {
                // `payment_state() == "unknown"`: 서버 거절이나 실패 표시만으로 미정산을 단정할 수 없다.
                lines.push((
                    OutputStream::Stderr,
                    match lang {
                        Lang::Ko => format!(
                            "△ 서명·전송했으나 정산 여부를 확인하지 못했습니다 (HTTP {http_status}) — 정산됐을 수 있습니다. 다시 결제하지 말고 지갑 내역을 먼저 확인하십시오."
                        ),
                        Lang::En => format!(
                            "△ Signed and sent, but settlement couldn't be confirmed (HTTP {http_status}) — it may have settled. Do not pay again; check wallet history first."
                        ),
                    },
                ));
            }
            lines.push((
                OutputStream::Stdout,
                match lang {
                    Lang::Ko => format!("  리소스  {resource}"),
                    Lang::En => format!("  resource  {resource}"),
                },
            ));
            // 판매자 증빙에 기재된 정산 tx(온체인 미검증).
            if !settlement_tx.is_empty() && matches!(evidence, SettlementEvidence::Verified { .. })
            {
                lines.push((
                    OutputStream::Stdout,
                    match lang {
                        Lang::Ko => format!("  정산 tx {settlement_tx} (판매자 증빙)"),
                        Lang::En => format!("  settle tx {settlement_tx} (seller's receipt)"),
                    },
                ));
            }
            if !settlement_explorer.is_empty() {
                lines.push((
                    OutputStream::Stdout,
                    match lang {
                        Lang::Ko => format!("  링크    {settlement_explorer}"),
                        Lang::En => format!("  link      {settlement_explorer}"),
                    },
                ));
            }
            if !settlement.is_empty() && evidence.record().is_some() {
                let preview: String = settlement.chars().take(24).collect();
                lines.push((
                    OutputStream::Stdout,
                    match lang {
                        Lang::Ko => format!("  정산증빙  {preview}…"),
                        Lang::En => format!("  receipt   {preview}…"),
                    },
                ));
            }
            let notice = format_x402_notice(out, lang);
            if !notice.is_empty() {
                lines.push((OutputStream::Stderr, notice));
            }
            lines.push((OutputStream::Stdout, format!("\n{}", body.text)));
        }
        X402Outcome::Cached {
            saved,
            pay_to,
            resource,
            cached_at,
            expires_at,
            body,
            ..
        } => lines.extend(crate::cached::cached_lines(
            &crate::cached::CachedView {
                saved,
                pay_to,
                resource,
                cached_at: *cached_at,
                expires_at: *expires_at,
                body,
            },
            now_secs(),
            lang,
        )),
    }
    lines
}

/// 거래 내역 항목에서 표시할 유효한 온체인 tx 해시를 선택한다(GUI `HistoryScreen.tsx`의 `rowFacts`와 동일 규칙).
/// `signed`·`expired`·`settled` 등의 `detail`은 인가 nonce이므로 tx 해시로 폴백하지 않으며,
/// 66자 `0x` 16진수 형식이 아닌 문자열도 해시로 출력하지 않는다.
pub(crate) fn history_tx_hash(e: &HistoryEntry) -> Option<&str> {
    let raw = match e.status.as_str() {
        "sent" | "unknown" | "reverted" | "received" => e.detail.trim(),
        "settled" => e.settle_tx.trim(),
        _ => "",
    };
    kura_mcp::x402::is_tx_hash(raw).then_some(raw)
}

/// 거래 내역 1건을 사람 읽기용 한 줄 문자열로 포맷한다(테스트 결정성을 위해 언어를 인자로 받음).
pub(crate) fn format_history_line(e: &HistoryEntry, now: u64, lang: Lang) -> String {
    // 입금(`received`)은 보낸 주소를 역방향 화살표로 표시한다.
    let counterpart = if e.status == "received" {
        if e.to.is_empty() {
            format!(
                "← {}",
                match lang {
                    Lang::Ko => "컨트랙트",
                    Lang::En => "a contract",
                }
            )
        } else {
            format!("← {}", shorten(&e.to))
        }
    } else {
        format!("→ {}", shorten(&e.to))
    };
    let mut line = format!(
        "{}  ·  {} {}  ·  {}  ·  {}",
        status_label(&e.status, lang),
        e.token,
        e.amount,
        rel_time(now, e.ts, lang),
        counterpart,
    );
    if let Some(hash) = history_tx_hash(e) {
        line.push_str(&format!("  ·  tx {}", shorten(hash)));
    }
    line
}
