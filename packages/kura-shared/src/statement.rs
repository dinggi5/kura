// 인쇄용 정산서 — 외부 요청·스크립트 없는 단일 HTML. 브라우저의 인쇄 → PDF 저장으로 보관한다.

use crate::export::{export_totals, export_vault_totals, local_datetime, Check, ExportRow};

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
    /// 돈이 나갔는지 아직 몰라 빠진 항목 수.
    pub pending: usize,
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

fn agent_label(id: &str, ko: bool) -> &str {
    match id {
        "antigravity" => "Antigravity",
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "claude-desktop" => {
            if ko {
                "Claude 데스크톱"
            } else {
                "Claude Desktop"
            }
        }
        "cursor" => "Cursor",
        "kura-worker" => {
            if ko {
                "Kura 워커"
            } else {
                "Kura Worker"
            }
        }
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
    for ((token, address), (inc, out)) in export_totals(rows) {
        h.push_str(&total_html(
            &token,
            &address,
            (t("받은 금액", "Received"), &inc),
            (t("보낸 금액", "Paid"), &out),
            meta.ko,
        ));
    }
    for ((token, address), (inc, out)) in export_vault_totals(rows) {
        h.push_str(&total_html(
            &token,
            &address,
            (t("금고에서 받음", "From vault"), &inc),
            (t("금고에 넣음", "To vault"), &out),
            meta.ko,
        ));
    }
    h.push_str("</div>");
    if rows.is_empty() {
        h.push_str(&format!(
            "<p class=\"empty\">{}</p>",
            if meta.pending > 0 {
                t(
                    "이 기간에 확인된 거래가 없습니다.",
                    "No confirmed transactions in this period.",
                )
            } else {
                t(
                    "이 기간에 오간 돈이 없습니다.",
                    "No money moved in this period.",
                )
            }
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
    let pending = if meta.pending == 0 {
        String::new()
    } else if meta.ko {
        format!(
            "<p>결과를 아직 모르는 {}건은 빠졌습니다. 앱의 거래 내역에서 확인하십시오.</p>",
            meta.pending
        )
    } else {
        format!(
            "<p>{} item(s) with no final result yet are left out. Check History in the app.</p>",
            meta.pending
        )
    };
    let print_hint = if cfg!(target_os = "macos") {
        ("⌘P 를 눌러 PDF 로 저장할 수 있습니다.", "Press ⌘P to save as PDF.")
    } else {
        ("Ctrl+P 를 눌러 PDF 로 저장할 수 있습니다.", "Press Ctrl+P to save as PDF.")
    };
    h.push_str(&format!(
        "<footer>{pending}<p>{}</p><p class=\"hint\">{}</p></footer></main></body></html>",
        t(
            "Kura 가 기록한 내역을 기준으로 만들었습니다. 받은 돈은 Kura 가 체인을 살핀 구간만 담기고, 가스비와 세금 계산은 포함하지 않습니다. «체인 확인 전» 은 보냈지만 체인에서 아직 확인하지 않은 거래, «판매자 보고» 는 판매자가 알린 정산을 체인에서 아직 확인하지 않은 항목입니다.",
            "Built from what Kura recorded. Received money covers only the span Kura scanned on chain. Gas fees and tax aren't included. “Not yet confirmed” marks a sent transaction not yet confirmed on chain, and “Seller-reported” marks a settlement the seller reported that hasn't been confirmed on chain yet.",
        ),
        t(
            print_hint.0,
            print_hint.1,
        ),
    ));
    h
}

/// 합계 한 칸. 등록 토큰은 받은 내역을 기록하지 않으므로 0 대신 기록하지 않는다고 적는다.
fn total_html(
    token: &str,
    address: &str,
    (in_label, inc): (&str, &str),
    (out_label, out): (&str, &str),
    ko: bool,
) -> String {
    let token = html_escape(token);
    let sign = |v: &str, s: &'static str| if v == "0" { "" } else { s };
    let received = if address.is_empty() {
        format!(
            "<p>{in_label} · {token}</p><b class=\"in\">{}{}</b><br>",
            sign(inc, "+"),
            html_escape(inc)
        )
    } else {
        String::new()
    };
    let note = match (address.is_empty(), ko) {
        (true, _) => "",
        (false, true) => "<div class=\"sub\">받은 내역은 기록하지 않습니다</div>",
        (false, false) => "<div class=\"sub\">Received amounts aren't recorded</div>",
    };
    format!(
        "<div class=\"total\">{received}<p>{out_label} · {token}</p><b>{}{}</b>{}{note}</div>",
        sign(out, "−"),
        html_escape(out),
        contract_html(address),
    )
}

fn contract_html(address: &str) -> String {
    if address.is_empty() {
        return String::new();
    }
    format!("<div class=\"sub mono\">{}</div>", html_escape(address))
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
    let vault = match r.vault_action.as_str() {
        "" => "",
        "vault_deposit" => t("금고 입금", "Vault deposit"),
        "vault_pull" => t("금고에서 충전", "Vault top-up"),
        _ => t("금고에서 회수", "Vault withdrawal"),
    };
    let reported = match r.check {
        Check::Confirmed => String::new(),
        Check::Submitted => format!(
            "<div class=\"sub\">{}</div>",
            t("체인 확인 전", "Not yet confirmed")
        ),
        Check::Reported => format!(
            "<div class=\"sub\">{}</div>",
            t("판매자 보고", "Seller-reported")
        ),
    };
    let tags: Vec<String> = [vault, agent_label(&r.agent, meta.ko), r.project.as_str()]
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
         <td class=\"n{cls}\">{sign}{} {}{}</td><td>{tx}{reported}</td><td>{}{receipt}</td></tr>",
        e(&local_datetime(r.ts, offset_of(r.ts))),
        e(&r.amount),
        e(&r.token),
        contract_html(&short(&r.token_address)),
        tags.join(" · "),
    )
}
