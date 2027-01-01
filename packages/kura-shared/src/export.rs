// 거래 내역 내보내기 — 실제로 돈이 오간 항목만 골라 범용 CSV 열로 바꾼다.
// 나라별 회계 형식과 세금 계산은 넣지 않는다. 어느 회계 도구든 열을 골라 가져가게 한다.

use crate::HistoryEntry;
use std::collections::BTreeMap;

/// 내보내기 1행. 금액은 항상 0 이상의 십진 문자열이고 방향은 `incoming`으로 나눈다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportRow {
    pub ts: u64,
    pub incoming: bool,
    /// 상대 주소(받은 항목은 보낸 주소, 나머지는 받는 주소). 컨트랙트 내부 입금은 빈 값.
    pub counterparty: String,
    pub amount: String,
    pub token: String,
    /// 등록 토큰의 계약 주소. 기호는 누구나 지을 수 있어 같은 기호의 다른 토큰을 이 값으로 구분한다.
    /// ETH·USDC는 빈 값.
    pub token_address: String,
    /// 체인 거래 해시(x402는 정산 해시). 모르면 빈 값.
    pub tx: String,
    pub project: String,
    pub agent: String,
    /// 서명된 조달 영수증의 응답 본문 SHA-256.
    pub receipt_sha256: String,
    /// x402 판매자 origin.
    pub seller: String,
    /// 금고 작업 종류(`vault_deposit`·`vault_pull`·`vault_withdraw`). 금고 이동이 아니면 빈 값.
    pub vault_action: String,
    pub check: Check,
}

/// 체인에서 결과를 확인했는지. 받은 돈은 체인 스캔으로만 기록되므로 늘 확인된 것이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Confirmed,
    /// 보낸 거래를 제출했지만 체인에서 아직 확인하지 않았다.
    Submitted,
    /// 판매자가 정산을 알렸지만 체인에서 아직 확인하지 않았다.
    Reported,
}

impl Check {
    pub fn as_str(self) -> &'static str {
        match self {
            Check::Confirmed => "confirmed",
            Check::Submitted => "submitted",
            Check::Reported => "reported",
        }
    }
}

/// 내보낼 범위. `from`·`to`는 유닉스 초 반열린 구간 `[from, to)`이고 `to == 0`은 끝 없음이다.
#[derive(Clone, Debug, Default)]
pub struct ExportFilter<'a> {
    pub from: u64,
    pub to: u64,
    /// 비어 있으면 모든 프로젝트.
    pub project: &'a str,
}

fn is_tx_hash(s: &str) -> bool {
    let s = s.trim();
    s.len() == 66 && s.starts_with("0x") && s.bytes().skip(2).all(|b| b.is_ascii_hexdigit())
}

/// 음이 아닌 십진 금액을 정수부가 있는 표기로 맞춘다. 송금 입력이 받는 `.5`·`1.`도 금액으로 읽는다.
fn decimal_text(raw: &str) -> Option<String> {
    let s = raw.trim();
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !digits(int) || !digits(frac) {
        return None;
    }
    let int = if int.is_empty() { "0" } else { int };
    Some(if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    })
}

/// 영수증 메시지에서 SHA-256을 꺼낸다. 서명 검증은 기록할 때 이미 거쳤다.
fn receipt_sha(e: &HistoryEntry) -> String {
    let Some(note) = &e.receipt else {
        return String::new();
    };
    serde_json::from_str::<serde_json::Value>(&note.message)
        .ok()
        .and_then(|v| v.get("sha256")?.as_str().map(str::to_owned))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .unwrap_or_default()
}

/// 돈이 실제로 오간 항목만 행으로 바꾼다. 차단·실패·대기·취소·만료·되돌림은 빠진다.
fn in_range<'a>(
    list: &'a [HistoryEntry],
    filter: &'a ExportFilter,
) -> impl Iterator<Item = &'a HistoryEntry> + 'a {
    list.iter()
        .filter(|e| e.ts >= filter.from && (filter.to == 0 || e.ts < filter.to))
        .filter(|e| filter.project.is_empty() || e.project == filter.project)
}

/// 돈이 오가지 않는 금고 관리 작업(생성·정책 변경·정지·재개).
pub fn is_vault_admin_action(action: &str) -> bool {
    matches!(
        action,
        "vault_create" | "vault_policy" | "vault_pause" | "vault_unpause"
    )
}

/// 금고 충전·회수는 받는 주소가 내 계정일 때만 들어온 돈이다.
fn is_incoming(e: &HistoryEntry) -> bool {
    if e.status == "received" {
        return true;
    }
    if crate::is_vault_inflow_action(&e.vault_action) {
        return !e.from.is_empty() && e.to.trim().eq_ignore_ascii_case(e.from.trim());
    }
    false
}

/// 회계 CSV·정산서에 포함할 항목인지 판별한다.
/// 금고 관리 작업, 타 주소로의 금고 이동(내 계정 지출이 아님), 소수 자릿수가 없는 임의 ERC-20 raw 회수는 제외한다.
fn is_exportable_vault_row(e: &HistoryEntry) -> bool {
    if is_vault_admin_action(&e.vault_action) {
        return false;
    }
    if crate::is_vault_inflow_action(&e.vault_action) {
        if !is_incoming(e) {
            return false;
        }
        let tok = e.token.trim();
        if tok.starts_with("0x") || tok.starts_with("0X") {
            return false;
        }
    }
    true
}

/// 돈이 나갔는지 아직 모르는 항목 수(확인 필요·정산 대기·정산 미확인). 내보내기에서 빠진다.
pub fn export_pending(list: &[HistoryEntry], filter: &ExportFilter) -> usize {
    in_range(list, filter)
        .filter(|e| is_exportable_vault_row(e))
        .filter(|e| matches!(e.status.as_str(), "unknown" | "signed" | "settle_failed"))
        .count()
}

pub fn export_rows(list: &[HistoryEntry], filter: &ExportFilter) -> Vec<ExportRow> {
    let mut rows: Vec<ExportRow> = in_range(list, filter)
        .filter(|e| is_exportable_vault_row(e))
        .filter_map(|e| {
            let tx = match e.status.as_str() {
                "received" | "sent" => e.detail.trim(),
                "settled" => e.settle_tx.trim(),
                _ => return None,
            };
            let amount = decimal_text(&e.amount)?;
            let incoming = is_incoming(e);
            let counterparty = if crate::is_vault_inflow_action(&e.vault_action)
                && incoming
                && !e.vault_address.trim().is_empty()
            {
                e.vault_address.trim().to_string()
            } else {
                e.to.trim().to_string()
            };
            Some(ExportRow {
                ts: e.ts,
                incoming,
                counterparty,
                amount,
                token: e.token.trim().to_string(),
                token_address: e.token_address.trim().to_string(),
                tx: if is_tx_hash(tx) {
                    tx.to_string()
                } else {
                    String::new()
                },
                project: e.project.clone(),
                agent: e.agent.clone(),
                receipt_sha256: receipt_sha(e),
                seller: e.origin.clone(),
                vault_action: e.vault_action.clone(),
                check: match e.status.as_str() {
                    _ if e.checked || e.status == "received" => Check::Confirmed,
                    "settled" => Check::Reported,
                    _ => Check::Submitted,
                },
            })
        })
        .collect();
    rows.sort_by_key(|r| r.ts);
    rows
}

/// 내역에 나온 프로젝트 이름(가나다순, 중복 없음).
pub fn export_projects(list: &[HistoryEntry]) -> Vec<String> {
    let mut v: Vec<String> = list
        .iter()
        .filter(|e| !e.project.is_empty())
        .map(|e| e.project.clone())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// 음이 아닌 십진 문자열 두 개를 정확히 더한다(부동소수 반올림 없음).
pub fn add_decimal(a: &str, b: &str) -> String {
    let split = |s: &str| {
        let (i, f) = s.split_once('.').unwrap_or((s, ""));
        (i.to_string(), f.to_string())
    };
    let (ai, af) = split(a);
    let (bi, bf) = split(b);
    let fl = af.len().max(bf.len());
    let il = ai.len().max(bi.len());
    let pad = |i: &str, f: &str| format!("{i:0>il$}{f:0<fl$}");
    let (x, y) = (pad(&ai, &af), pad(&bi, &bf));
    let mut out = Vec::with_capacity(x.len() + 1);
    let mut carry = 0;
    for (p, q) in x.bytes().rev().zip(y.bytes().rev()) {
        let d = (p - b'0') + (q - b'0') + carry;
        out.push(b'0' + d % 10);
        carry = d / 10;
    }
    if carry > 0 {
        out.push(b'1');
    }
    out.reverse();
    let digits = String::from_utf8(out).unwrap_or_default();
    let (int, frac) = digits.split_at(digits.len() - fl);
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    }
}

/// 합계를 나누는 기준 — (기호, 계약 주소).
pub type AssetKey = (String, String);

/// 토큰별 받은 합계·보낸 합계. 금고 이동은 벌거나 쓴 돈이 아니므로 빠진다.
pub fn export_totals(rows: &[ExportRow]) -> BTreeMap<AssetKey, (String, String)> {
    sum_by_asset(rows.iter().filter(|r| r.vault_action.is_empty()))
}

/// 토큰별 금고에서 들어온 합계·금고로 넣은 합계.
pub fn export_vault_totals(rows: &[ExportRow]) -> BTreeMap<AssetKey, (String, String)> {
    sum_by_asset(rows.iter().filter(|r| !r.vault_action.is_empty()))
}

fn sum_by_asset<'a>(
    rows: impl Iterator<Item = &'a ExportRow>,
) -> BTreeMap<AssetKey, (String, String)> {
    let mut m: BTreeMap<AssetKey, (String, String)> = BTreeMap::new();
    for r in rows {
        let t = m
            .entry((r.token.clone(), r.token_address.clone()))
            .or_insert(("0".into(), "0".into()));
        let side = if r.incoming { &mut t.0 } else { &mut t.1 };
        *side = add_decimal(side, &r.amount);
    }
    m
}

/// 시간대를 붙인 ISO 8601(`2026-12-25T22:45:00+09:00`).
pub fn iso_datetime(ts: u64, offset_secs: i64) -> String {
    let sign = if offset_secs < 0 { '-' } else { '+' };
    let off = offset_secs.unsigned_abs();
    format!(
        "{}{sign}{:02}:{:02}",
        local_datetime(ts, offset_secs).replacen(' ', "T", 1),
        off / 3600,
        off % 3600 / 60
    )
}

/// 유닉스 초와 UTC 오프셋(초)으로 `YYYY-MM-DD HH:MM:SS` 를 만든다.
pub fn local_datetime(ts: u64, offset_secs: i64) -> String {
    let t = ts as i64 + offset_secs;
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // 그레고리력 변환(Howard Hinnant, days_from_civil 의 역).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// 스프레드시트가 수식으로 읽을 수 있는 첫 글자를 무력화하고 RFC 4180 규칙으로 감싼다.
pub fn csv_cell(raw: &str) -> String {
    let risky = raw.chars().next().is_some_and(|c| {
        matches!(
            c,
            '=' | '+' | '-' | '@' | '\t' | '\r' | '\n' | '＝' | '＋' | '－' | '＠'
        )
    });
    let v = if risky {
        format!("'{raw}")
    } else {
        raw.to_string()
    };
    if v.contains([',', '"', '\r', '\n']) || v != v.trim() {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

/// CSV 머리글. 회계 도구가 이름으로 열을 고를 수 있게 언어와 무관하게 고정한다.
pub const CSV_HEADER: [&str; 15] = [
    "date",
    "direction",
    "counterparty",
    "counterparty_name",
    "amount",
    "token",
    "tx",
    "project",
    "agent",
    "receipt_sha256",
    "seller",
    "status",
    "unix_time",
    "token_address",
    "vault_action",
];

/// UTF-8 BOM + CRLF CSV. `name_of`는 주소록 이름, `offset_of`는 그 시각의 지역 UTC 오프셋(초)이다.
pub fn export_csv(
    rows: &[ExportRow],
    name_of: impl Fn(&str) -> Option<String>,
    offset_of: impl Fn(u64) -> i64,
) -> String {
    let mut out = String::from("\u{feff}");
    out.push_str(&CSV_HEADER.join(","));
    out.push_str("\r\n");
    for r in rows {
        let name = name_of(&r.counterparty).unwrap_or_default();
        let cells = [
            iso_datetime(r.ts, offset_of(r.ts)),
            (if r.incoming { "in" } else { "out" }).to_string(),
            r.counterparty.clone(),
            name,
            r.amount.clone(),
            r.token.clone(),
            r.tx.clone(),
            r.project.clone(),
            r.agent.clone(),
            r.receipt_sha256.clone(),
            r.seller.clone(),
            r.check.as_str().to_string(),
            r.ts.to_string(),
            r.token_address.clone(),
            r.vault_action.clone(),
        ];
        let line: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}
