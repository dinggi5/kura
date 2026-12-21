// 위임장(AI 예산) 한 판의 경계 판정과 «AI 예산 밖» 거절 문구.

use crate::agent_spend::{decimal, usdc_text};
use crate::i18n::{tf, ts};
use crate::policy::MandateBody;
use alloy::primitives::U256;

/// 위임장 밖의 이유(판정 순서: 키 변경 → 만료 → 판매자 → 토큰 → 총액 → 일일).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outside {
    Stale,
    Expired,
    Seller,
    Token,
    Total { left: U256 },
    Daily { left: U256 },
}

/// 위임장 한 판과 사용액으로 이번 결제가 밖인지 판정한다.
pub(crate) fn mandate_outside(
    body: &MandateBody,
    stale: bool,
    seller: &str,
    amount: Option<U256>,
    (used, used_today): (U256, U256),
    now: u64,
) -> Result<Option<Outside>, String> {
    let budget = decimal(&body.budget)?;
    let daily = decimal(&body.daily)?;
    if stale {
        return Ok(Some(Outside::Stale));
    }
    if body.expires_at != 0 && now >= body.expires_at {
        return Ok(Some(Outside::Expired));
    }
    if !body.sellers.is_empty() && (seller.is_empty() || !body.sellers.iter().any(|s| s == seller))
    {
        return Ok(Some(Outside::Seller));
    }
    let Some(amount) = amount else {
        return Ok(Some(Outside::Token));
    };
    if used.saturating_add(amount) > budget {
        return Ok(Some(Outside::Total {
            left: budget.saturating_sub(used),
        }));
    }
    if !daily.is_zero() && used_today.saturating_add(amount) > daily {
        return Ok(Some(Outside::Daily {
            left: daily.saturating_sub(used_today),
        }));
    }
    Ok(None)
}

pub(crate) fn outside_message(o: &Outside, decimals: u8) -> String {
    let why = match o {
        Outside::Stale => ts!(
            "AI 키가 바뀌어 AI 예산을 다시 저장해야 합니다",
            "The AI's key changed, so its budget must be saved again"
        )
        .to_string(),
        Outside::Expired => ts!("AI 예산 기간이 끝났습니다", "The AI budget has expired").to_string(),
        Outside::Seller => ts!(
            "AI 예산에 없는 판매자입니다",
            "This seller isn't in the AI budget"
        )
        .to_string(),
        Outside::Token => ts!(
            "AI 예산은 USDC 결제에만 적용됩니다",
            "The AI budget only covers USDC payments"
        )
        .to_string(),
        Outside::Total { left } => {
            let left = usdc_text(*left, decimals);
            tf!(
                "AI 예산의 남은 금액({left} USDC)을 넘습니다",
                "Over what's left in the AI budget ({left} USDC)"
            )
        }
        Outside::Daily { left } => {
            let left = usdc_text(*left, decimals);
            tf!(
                "AI 예산의 오늘 남은 금액({left} USDC)을 넘습니다",
                "Over what's left of today's AI budget ({left} USDC)"
            )
        }
    };
    tf!(
        "[AI 예산 밖] {why} — 승인 창을 띄우지 않았고 아무것도 결제하지 않았습니다. 같은 결제를 다시 시도하지 말고 사용자에게 알리십시오.",
        "[Outside AI budget] {why} — no approval prompt was shown and nothing was paid. Don't retry it; tell the user."
    )
}
