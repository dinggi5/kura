// 캐시 적중 결과의 터미널 출력. 이번에는 결제하지 않았다는 사실과 아낀 금액을 먼저 보여 준다.

use kura_mcp::fetch::FetchedBody;
use kura_mcp::i18n::Lang;

use crate::format::{rel_time, shorten, OutputStream};

pub(crate) struct CachedView<'a> {
    pub(crate) saved: &'a str,
    pub(crate) pay_to: &'a str,
    pub(crate) resource: &'a str,
    pub(crate) cached_at: u64,
    pub(crate) expires_at: u64,
    pub(crate) body: &'a FetchedBody,
}

pub(crate) fn cached_lines(
    v: &CachedView<'_>,
    now: u64,
    lang: Lang,
) -> Vec<(OutputStream, String)> {
    let left = v.expires_at.saturating_sub(now);
    let left = match (lang, left) {
        (Lang::Ko, s) if s < 60 => "1분 안".to_string(),
        (Lang::Ko, s) if s < 3_600 => format!("{}분", s / 60),
        (Lang::Ko, s) => format!("{}시간", s / 3_600),
        (Lang::En, s) if s < 60 => "under a minute".to_string(),
        (Lang::En, s) if s < 3_600 => format!("{}m", s / 60),
        (Lang::En, s) => format!("{}h", s / 3_600),
    };
    let bought = rel_time(now, v.cached_at, lang);
    let head = match lang {
        Lang::Ko => format!(
            "✓ 저장된 응답 — 다시 결제하지 않았습니다 ({} USDC 아낌 · {})",
            v.saved,
            shorten(v.pay_to)
        ),
        Lang::En => format!(
            "✓ Cached response — not paid again (saved {} USDC · {})",
            v.saved,
            shorten(v.pay_to)
        ),
    };
    let detail = match lang {
        Lang::Ko => format!(
            "  리소스  {}\n  산 시각  {bought} · 남은 보관  {left} · 새로 사려면 --fresh",
            v.resource
        ),
        Lang::En => format!(
            "  resource  {}\n  bought    {bought} · kept for {left} more · use --fresh to buy again",
            v.resource
        ),
    };
    vec![
        (OutputStream::Stdout, head),
        (OutputStream::Stdout, detail),
        (OutputStream::Stdout, format!("\n{}", v.body.text)),
    ]
}
