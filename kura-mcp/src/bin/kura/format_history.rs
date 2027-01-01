// 거래 내역 한 줄 포맷 및 온체인 tx 해시 추출(금고 작업 라벨·방향 포함).

use super::{rel_time, shorten, status_label};
use kura_mcp::i18n::Lang;
use kura_mcp::wallet::HistoryEntry;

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

/// 금고 작업 한글·영문 짧은 표기.
fn vault_action_label(action: &str, lang: Lang) -> Option<&'static str> {
    Some(match (action, lang) {
        ("vault_create", Lang::Ko) => "금고 생성",
        ("vault_create", Lang::En) => "Vault create",
        ("vault_deposit", Lang::Ko) => "금고 입금",
        ("vault_deposit", Lang::En) => "Vault deposit",
        ("vault_pull", Lang::Ko) => "금고 충전",
        ("vault_pull", Lang::En) => "Vault pull",
        ("vault_policy", Lang::Ko) => "금고 정책",
        ("vault_policy", Lang::En) => "Vault policy",
        ("vault_pause", Lang::Ko) => "금고 정지",
        ("vault_pause", Lang::En) => "Vault pause",
        ("vault_unpause", Lang::Ko) => "금고 재개",
        ("vault_unpause", Lang::En) => "Vault resume",
        ("vault_withdraw", Lang::Ko) => "금고 회수",
        ("vault_withdraw", Lang::En) => "Vault withdraw",
        _ => return None,
    })
}

/// 거래 내역 1건을 사람 읽기용 한 줄 문자열로 포맷한다(테스트 결정성을 위해 언어를 인자로 받음).
pub(crate) fn format_history_line(e: &HistoryEntry, now: u64, lang: Lang) -> String {
    let vault_in = kura_mcp::policy::is_vault_inflow_action(&e.vault_action)
        && !e.from.is_empty()
        && e.to.trim().eq_ignore_ascii_case(e.from.trim());
    // 입금(`received`)과 본인 수령 금고 충전·회수는 역방향 화살표로 표시한다.
    let counterpart = if e.status == "received" || vault_in {
        let addr = if vault_in && !e.vault_address.is_empty() {
            e.vault_address.as_str()
        } else {
            e.to.as_str()
        };
        if addr.is_empty() {
            format!(
                "← {}",
                match lang {
                    Lang::Ko => "컨트랙트",
                    Lang::En => "a contract",
                }
            )
        } else {
            format!("← {}", shorten(addr))
        }
    } else {
        format!("→ {}", shorten(&e.to))
    };
    let label = match vault_action_label(&e.vault_action, lang) {
        Some(v) if e.status == "sent" => v.to_string(),
        Some(v) => format!("{v} ({})", status_label(&e.status, lang)),
        None => status_label(&e.status, lang).to_string(),
    };
    let mut line = if kura_mcp::policy::export::is_vault_admin_action(&e.vault_action) {
        format!(
            "{}  ·  {}  ·  {}",
            label,
            rel_time(now, e.ts, lang),
            counterpart,
        )
    } else {
        format!(
            "{}  ·  {} {}  ·  {}  ·  {}",
            label,
            e.token,
            e.amount,
            rel_time(now, e.ts, lang),
            counterpart,
        )
    };
    // 등록 토큰은 기호가 겹칠 수 있어 계약 주소를 함께 적는다.
    if !e.token_address.is_empty() {
        let name = match lang {
            Lang::Ko => "토큰 계약",
            Lang::En => "token contract",
        };
        line.push_str(&format!("  ·  {name} {}", shorten(&e.token_address)));
    }
    if let Some(hash) = history_tx_hash(e) {
        line.push_str(&format!("  ·  tx {}", shorten(hash)));
    }
    line
}
