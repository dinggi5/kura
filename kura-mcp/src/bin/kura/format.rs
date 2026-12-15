// CLI 출력 포맷터와 JSON 직렬화 헬퍼.
// 주소 축약·금액 소수점 정리·상대 시간·상태 라벨·ERC-8004 요약 문자열을 제공한다.

use std::time::{SystemTime, UNIX_EPOCH};

use kura_mcp::erc8004::AgentTrust;
use kura_mcp::flow::X402Outcome;
use kura_mcp::i18n::Lang;
use kura_mcp::{tf, ts};

/// ERC-8004 대조 결과를 한 줄 요약으로 포맷한다(안전 판정 없이 사실만 표시).
pub(crate) fn agent_line(a: &AgentTrust) -> String {
    if !a.registered {
        return tf!(
            "온체인에 없는 에이전트 번호예요 (#{})",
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
        .map_err(|e| tf!("직렬화 실패: {e}", "Couldn't serialize the output: {e}"))?;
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
        "signed" => ("서명됨(정산대기)", "signed (awaiting settlement)"),
        "settled" => ("정산됨", "settled"),
        "settle_failed" => ("정산실패", "settlement failed"),
        "unknown" => ("확인 필요", "unconfirmed"),
        "received" => ("받음", "received"),
        "reverted" => ("되돌려짐", "reverted"),
        "expired" => ("만료(안 나감)", "expired (not paid)"),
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

/// 0x 주소·해시를 앞 6자·뒤 4자로 축약한다.
pub(crate) fn shorten(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "-".into();
    }
    if s.len() <= 12 {
        return s.to_string();
    }
    format!("{}…{}", &s[..6], &s[s.len() - 4..])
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
