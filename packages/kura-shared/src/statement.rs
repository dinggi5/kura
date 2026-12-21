// 인쇄용 정산서 — 외부 요청·스크립트 없는 단일 HTML. 브라우저의 인쇄 → PDF 저장으로 보관한다.

use crate::export::{export_totals, local_datetime, ExportRow};

/// 정산서 머리에 적는 값. 문자열은 호출자가 언어에 맞게 준비한다.
pub struct StatementMeta<'a> {
    pub ko: bool,
    pub account: &'a str,
    pub account_label: &'a str,
    pub chain: &'a str,
    /// 탐색기 거래 URL 접두(`https://basescan.org/tx/`).
    pub explorer_tx: &'a str,
    pub period: &'a str,
    pub project: &'a str,
    pub generated_ts: u64,
}

/// HTML 본문·속성 어디에 넣어도 안전하게 바꾼다.
pub fn html_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

fn short(s: &str) -> String {
    if s.len() > 14 && s.is_ascii() {
        format!("{}…{}", &s[..8], &s[s.len() - 6..])
    } else {
        s.to_string()
    }
}

fn agent_label(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    }
}

const STYLE: &str = r#"
:root{--fg:#1D1D1F;--dim:#48484A;--faint:#6E6E73;--line:#E5E5EA;--surface:#F5F5F7;--ok:#3182F6}
*{box-sizing:border-box}
body{margin:0;color:var(--fg);background:#fff;font:13px/1.6 -apple-system,BlinkMacSystemFont,"Apple SD Gothic Neo","Segoe UI",sans-serif;-webkit-font-smoothing:antialiased}
main{max-width:60rem;margin:0 auto;padding:4rem 2rem 5rem}
.eyebrow{font-size:11px;letter-spacing:.08em;text-transform:uppercase;color:var(--faint)}
h1{font-size:26px;letter-spacing:-.02em;margin:.4rem 0 2rem}
dl{display:grid;grid-template-columns:max-content 1fr;gap:.35rem 1.5rem;margin:0 0 2.5rem}
dt{color:var(--faint)}dd{margin:0}
.totals{display:flex;flex-wrap:wrap;gap:1rem;margin:0 0 3rem}
.total{background:var(--surface);border-radius:14px;padding:1rem 1.25rem;min-width:13rem}
.total p{margin:0;color:var(--faint)}.total b{font-size:17px;font-weight:600}
table{width:100%;border-collapse:collapse}
th{text-align:left;font-weight:400;color:var(--faint);padding:0 .75rem .6rem 0;font-size:12px}
td{padding:.65rem .75rem .65rem 0;vertical-align:top;border-top:1px solid var(--line)}
td.n,th.n{text-align:right;white-space:nowrap}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:11.5px}
.sub{color:var(--faint);font-size:11.5px;word-break:break-all}
.in{color:var(--ok)}
a{color:inherit;text-decoration:none;white-space:nowrap}
.empty{color:var(--faint);padding:2rem 0}
footer{margin-top:3rem;color:var(--faint);font-size:12px}
.hint{margin-top:.5rem}
@page{size:A4;margin:14mm}
@media print{main{padding:0;max-width:none}.hint{display:none}tr{break-inside:avoid}}
"#;

/// 정산서 HTML 한 장을 만든다. `name_of`는 주소록 이름, `offset_of`는 그 시각의 지역 UTC 오프셋(초)이다.
pub fn statement_html(
    rows: &[ExportRow],
    meta: &StatementMeta,
    name_of: impl Fn(&str) -> Option<String>,
    offset_of: impl Fn(u64) -> i64,
) -> String {
    let t = |ko: &'static str, en: &'static str| if meta.ko { ko } else { en };
    let e = html_escape;
    let mut h = String::new();
    h.push_str(&format!(
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>{} · {}</title><style>{STYLE}</style></head><body><main>",
        t("ko", "en"),
        t("Kura 정산서", "Kura statement"),
        e(meta.period),
    ));
    h.push_str(&format!(
        "<p class=\"eyebrow\">Kura</p><h1>{}</h1><dl>",
        t("정산서", "Statement")
    ));
    let mut dl = |k: &str, v: String| h.push_str(&format!("<dt>{k}</dt><dd>{v}</dd>"));
    dl(t("기간", "Period"), e(meta.period));
    let label = if meta.account_label.is_empty() {
        String::new()
    } else {
        format!("{} · ", e(meta.account_label))
    };
    dl(
        t("계정", "Account"),
        format!("{label}<span class=\"mono\">{}</span>", e(meta.account)),
    );
    dl(t("네트워크", "Network"), e(meta.chain));
    if !meta.project.is_empty() {
        dl(t("프로젝트", "Project"), e(meta.project));
    }
    dl(
        t("만든 시각", "Generated"),
        local_datetime(meta.generated_ts, offset_of(meta.generated_ts)),
    );
    h.push_str("</dl><div class=\"totals\">");
    for (token, (inc, out)) in export_totals(rows) {
        h.push_str(&format!(
            "<div class=\"total\"><p>{} · {}</p><b class=\"in\">+{}</b><br><p>{} · {}</p><b>−{}</b></div>",
            t("받은 금액", "Received"),
            e(&token),
            e(&inc),
            t("보낸 금액", "Paid"),
            e(&token),
            e(&out),
        ));
    }
    h.push_str("</div>");
    if rows.is_empty() {
        h.push_str(&format!(
            "<p class=\"empty\">{}</p>",
            t(
                "이 기간에 오간 돈이 없습니다.",
                "No money moved in this period."
            )
        ));
    } else {
        h.push_str(&format!(
            "<table><thead><tr><th>{}</th><th>{}</th><th class=\"n\">{}</th><th>{}</th><th>{}</th></tr></thead><tbody>",
            t("날짜", "Date"),
            t("상대", "Counterparty"),
            t("금액", "Amount"),
            t("정산 tx", "Settlement tx"),
            t("AI · 프로젝트", "AI · Project"),
        ));
        for r in rows {
            h.push_str(&row_html(r, meta, &name_of, &offset_of));
        }
        h.push_str("</tbody></table>");
    }
    h.push_str(&format!(
        "<footer><p>{}</p><p class=\"hint\">{}</p></footer></main></body></html>",
        t(
            "체인 기록을 기준으로 만들었으며 세금 계산은 포함하지 않습니다. «판매자 보고» 는 판매자가 알린 정산을 체인에서 아직 확인하지 않은 항목입니다.",
            "Built from on-chain records. Tax is not calculated. “Seller-reported” marks a settlement the seller reported that hasn't been confirmed on chain yet.",
        ),
        t(
            "⌘P 를 눌러 PDF 로 저장할 수 있습니다.",
            "Press ⌘P to save as PDF.",
        ),
    ));
    h
}

fn row_html(
    r: &ExportRow,
    meta: &StatementMeta,
    name_of: &impl Fn(&str) -> Option<String>,
    offset_of: &impl Fn(u64) -> i64,
) -> String {
    let t = |ko: &'static str, en: &'static str| if meta.ko { ko } else { en };
    let e = html_escape;
    let who = match (name_of(&r.counterparty), r.counterparty.is_empty()) {
        (Some(n), _) => format!(
            "{}<div class=\"sub mono\">{}</div>",
            e(&n),
            e(&r.counterparty)
        ),
        (None, true) => t("컨트랙트에서", "From a contract").to_string(),
        (None, false) => format!("<span class=\"mono\">{}</span>", e(&r.counterparty)),
    };
    let seller = if r.seller.is_empty() {
        String::new()
    } else {
        format!("<div class=\"sub\">{}</div>", e(&r.seller))
    };
    let tx = if r.tx.is_empty() {
        "—".to_string()
    } else {
        format!(
            "<a class=\"mono\" href=\"{}{}\">{}</a>",
            e(meta.explorer_tx),
            e(&r.tx),
            e(&short(&r.tx))
        )
    };
    let reported = if r.unconfirmed {
        format!(
            "<div class=\"sub\">{}</div>",
            t("판매자 보고", "Seller-reported")
        )
    } else {
        String::new()
    };
    let tags: Vec<String> = [agent_label(&r.agent), r.project.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| e(s))
        .collect();
    let receipt = if r.receipt_sha256.is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"sub\">{} SHA-256 <span class=\"mono\">{}</span></div>",
            t("영수증", "Receipt"),
            e(&r.receipt_sha256)
        )
    };
    let (sign, cls) = if r.incoming {
        ("+", " in")
    } else {
        ("−", "")
    };
    format!(
        "<tr><td class=\"mono\">{}</td><td>{who}{seller}</td>\
         <td class=\"n{cls}\">{sign}{} {}</td><td>{tx}{reported}</td><td>{}{receipt}</td></tr>",
        e(&local_datetime(r.ts, offset_of(r.ts))),
        e(&r.amount),
        e(&r.token),
        tags.join(" · "),
    )
}
