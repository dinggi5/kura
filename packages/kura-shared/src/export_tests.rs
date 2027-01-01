use crate::export::*;
use crate::statement::{html_escape, statement_html, StatementMeta};
use crate::{HistoryEntry, SignedNote};

const TX: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";
const SHA: &str = "ab00000000000000000000000000000000000000000000000000000000000000";

fn entry(ts: u64, status: &str, amount: &str, detail: &str) -> HistoryEntry {
    HistoryEntry {
        ts,
        token: "USDC".into(),
        to: "0x2222222222222222222222222222222222222222".into(),
        amount: amount.into(),
        status: status.into(),
        detail: detail.into(),
        ..Default::default()
    }
}

fn plain_meta() -> StatementMeta<'static> {
    StatementMeta {
        ko: true,
        account: "0xabc",
        account_label: "",
        chain: "Base",
        explorer_tx: "https://basescan.org/tx/",
        period: "2026-12",
        project: "",
        generated_ts: 0,
        pending: 0,
    }
}

fn no_name(_: &str) -> Option<String> {
    None
}

/// 돈이 오간 항목만 남기고 시각 오름차순으로 정렬한다.
#[test]
fn rows_keep_only_moved_money() {
    let mut x402 = entry(30, "settled", "0.01", "0xnonce");
    x402.settle_tx = TX.into();
    x402.agent = "claude-code".into();
    x402.project = "alpha".into();
    x402.origin = "https://api.example".into();
    let list = vec![
        x402,
        entry(20, "received", "5", TX),
        entry(10, "sent", "1.5", TX),
        entry(11, "blocked", "9", "한도 초과"),
        entry(12, "failed", "9", "rpc"),
        entry(13, "signed", "9", "0xnonce"),
        entry(14, "unknown", "9", TX),
        entry(15, "reverted", "9", TX),
        entry(16, "canceled", "9", "0xnonce"),
        entry(17, "expired", "9", "0xnonce"),
        entry(18, "settle_failed", "9", "0xnonce"),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    assert_eq!(
        rows.iter().map(|r| r.ts).collect::<Vec<_>>(),
        vec![10, 20, 30]
    );
    assert!(!rows[0].incoming && rows[1].incoming);
    assert_eq!(rows[2].tx, TX);
    assert_eq!(rows[2].check, Check::Reported);
    assert_eq!(rows[0].check, Check::Submitted);
    assert_eq!(rows[1].check, Check::Confirmed);
    assert_eq!(export_pending(&list, &ExportFilter::default()), 3);
    assert_eq!(rows[2].seller, "https://api.example");
}

/// 금고 관리·타 주소 이동·임의 ERC-20 raw 회수는 빠지고, 본인 수령 충전·회수는 금고를 상대로 들어온 돈이다.
#[test]
fn rows_classify_vault_actions() {
    const ME: &str = "0x3333333333333333333333333333333333333333";
    const VAULT: &str = "0x5555555555555555555555555555555555555555";
    let vault = |ts: u64, action: &str, status: &str, to: &str| {
        let mut e = entry(ts, status, "1", TX);
        e.vault_action = action.into();
        e.vault_address = VAULT.into();
        e.from = ME.into();
        e.to = to.into();
        e
    };
    let other = "0x2222222222222222222222222222222222222222";
    let mut raw_erc20 = vault(10, "vault_withdraw", "sent", ME);
    raw_erc20.token = "0x8888888888888888888888888888888888888888".into();
    raw_erc20.amount = "1000000000000000000".into();
    let list = vec![
        vault(1, "vault_create", "sent", VAULT),
        vault(2, "vault_policy", "sent", VAULT),
        vault(3, "vault_pause", "unknown", VAULT),
        vault(4, "vault_unpause", "unknown", VAULT),
        vault(5, "vault_deposit", "sent", VAULT),
        vault(6, "vault_pull", "sent", &ME.to_ascii_uppercase().replacen("0X", "0x", 1)),
        vault(7, "vault_pull", "sent", other),
        vault(8, "vault_withdraw", "sent", ME),
        vault(9, "vault_withdraw", "unknown", ME),
        raw_erc20,
        vault(11, "vault_withdraw", "unknown", other),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    assert_eq!(
        rows.iter()
            .map(|r| (r.ts, r.incoming, r.counterparty.as_str()))
            .collect::<Vec<_>>(),
        vec![(5, false, VAULT), (6, true, VAULT), (8, true, VAULT)]
    );
    assert_eq!(export_pending(&list, &ExportFilter::default()), 1);
    let mut orphan = vault(12, "vault_pull", "sent", ME);
    orphan.from.clear();
    assert!(export_rows(&[orphan], &ExportFilter::default()).is_empty());
    for action in ["vault_create", "vault_policy", "vault_pause", "vault_unpause"] {
        assert!(is_vault_admin_action(action));
    }
    for action in ["", "vault_deposit", "vault_pull", "vault_withdraw"] {
        assert!(!is_vault_admin_action(action));
    }
}

/// 기간은 반열린 구간이고 프로젝트를 고르면 그 프로젝트만 남는다.
#[test]
fn rows_follow_period_and_project() {
    let mut a = entry(100, "sent", "1", TX);
    a.project = "alpha".into();
    let b = entry(200, "sent", "2", TX);
    let list = vec![a, b, entry(300, "sent", "3", TX)];
    let f = ExportFilter {
        from: 100,
        to: 300,
        project: "",
    };
    assert_eq!(export_rows(&list, &f).len(), 2);
    let f = ExportFilter {
        from: 0,
        to: 0,
        project: "alpha",
    };
    let rows = export_rows(&list, &f);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].amount, "1");
    assert_eq!(export_projects(&list), vec!["alpha".to_string()]);
}

/// 해시가 아닌 detail·이상한 금액은 내보내지 않는다.
#[test]
fn rows_drop_malformed_values() {
    let list = vec![
        entry(1, "sent", "1", "not-a-hash"),
        entry(2, "sent", "-1", TX),
        entry(3, "sent", "=1+1", TX),
        entry(4, "sent", ".", TX),
        entry(5, "sent", "1.2.3", TX),
        entry(6, "sent", "", TX),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tx, "");
}

/// 송금 입력이 받는 `.5`·`1.` 표기는 빠뜨리지 않고 같은 금액으로 적는다.
#[test]
fn rows_keep_shorthand_decimals() {
    let list = vec![
        entry(1, "sent", ".5", TX),
        entry(2, "sent", "1.", TX),
        entry(3, "sent", "2.50", TX),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    let amounts: Vec<&str> = rows.iter().map(|r| r.amount.as_str()).collect();
    assert_eq!(amounts, ["0.5", "1", "2.50"]);
    assert_eq!(export_totals(&rows)[&("USDC".to_string(), String::new())].1, "4");
}

/// 금고 이동은 행으로 남기되 받은·보낸 합계와 섞지 않는다.
#[test]
fn vault_moves_stay_out_of_money_totals() {
    const ME: &str = "0x3333333333333333333333333333333333333333";
    let vault = |ts: u64, action: &str, amount: &str, to: &str| {
        let mut e = entry(ts, "sent", amount, TX);
        e.vault_action = action.into();
        e.vault_address = "0x5555555555555555555555555555555555555555".into();
        e.from = ME.into();
        e.to = to.into();
        e
    };
    let list = [
        vault(1, "vault_deposit", "100", "0x5555555555555555555555555555555555555555"),
        vault(2, "vault_pull", "30", ME),
        entry(3, "sent", "7", TX),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    let usdc = ("USDC".to_string(), String::new());
    assert_eq!(export_totals(&rows)[&usdc], ("0".into(), "7".into()));
    assert_eq!(export_vault_totals(&rows)[&usdc], ("30".into(), "100".into()));

    assert_eq!(CSV_HEADER[14], "vault_action");
    let csv = export_csv(&rows, no_name, |_| 0);
    let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
    assert!(lines[1].ends_with(",submitted,1,,vault_deposit"));
    assert!(lines[3].ends_with(",submitted,3,,"));

    let html = statement_html(&rows, &plain_meta(), no_name, |_| 0);
    assert!(html.contains("금고에 넣음 · USDC</p><b>−100</b>"));
    assert!(html.contains("보낸 금액 · USDC</p><b>−7</b>"));
}

/// 서명된 영수증의 SHA-256을 꺼낸다.
#[test]
fn rows_carry_receipt_hash() {
    let mut e = entry(1, "settled", "0.5", "0xnonce");
    e.receipt = Some(SignedNote {
        message: format!("{{\"sha256\":\"{SHA}\"}}"),
        signer: String::new(),
        sig: String::new(),
    });
    let rows = export_rows(&[e], &ExportFilter::default());
    assert_eq!(rows[0].receipt_sha256, SHA);
}

/// 수식으로 읽힐 수 있는 첫 글자는 작은따옴표로 막고 따옴표·쉼표는 감싼다.
#[test]
fn csv_cells_resist_formula_injection() {
    assert_eq!(csv_cell("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
    assert_eq!(csv_cell("+1"), "'+1");
    assert_eq!(csv_cell("-1"), "'-1");
    assert_eq!(csv_cell("@SUM(A1)"), "'@SUM(A1)");
    assert_eq!(csv_cell("\tx"), "'\tx");
    assert_eq!(csv_cell("＝1"), "'＝1");
    assert_eq!(csv_cell("a,b"), "\"a,b\"");
    assert_eq!(csv_cell("line\nbreak"), "\"line\nbreak\"");
    assert_eq!(csv_cell("plain"), "plain");
}

/// 머리글·BOM·CRLF 를 지키고 주소록 이름에 든 수식도 막는다.
#[test]
fn csv_has_header_and_safe_names() {
    let mut e = entry(0, "received", "5", TX);
    e.to = "0x2222222222222222222222222222222222222222".into();
    let rows = export_rows(&[e], &ExportFilter::default());
    let csv = export_csv(&rows, |_| Some("=cmd|' /C calc'!A0".into()), |_| 9 * 3600);
    assert!(csv.starts_with('\u{feff}'));
    let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
    assert_eq!(lines[0], CSV_HEADER.join(","));
    assert!(lines[1].starts_with("1970-01-01T09:00:00+09:00,in,0x2222"));
    assert!(lines[1].contains(",'=cmd|' /C calc'!A0,"));
    assert!(lines[1].ends_with(",confirmed,0,,"));
}

/// 십진 덧셈은 자리 올림과 끝 0 정리를 정확히 한다.
#[test]
fn decimal_addition_is_exact() {
    assert_eq!(add_decimal("0.1", "0.2"), "0.3");
    assert_eq!(add_decimal("999.999999", "0.000001"), "1000");
    assert_eq!(add_decimal("0", "0"), "0");
    assert_eq!(
        add_decimal("12", "0.000000000000000001"),
        "12.000000000000000001"
    );
    let rows = export_rows(
        &[
            entry(1, "sent", "0.1", TX),
            entry(2, "sent", "0.2", TX),
            entry(3, "received", "7", TX),
        ],
        &ExportFilter::default(),
    );
    let t = export_totals(&rows);
    assert_eq!(t[&("USDC".to_string(), String::new())], ("7".to_string(), "0.3".to_string()));
}

/// 윤년·음수 오프셋·세기 경계 날짜를 맞게 바꾼다.
#[test]
fn local_datetime_matches_calendar() {
    assert_eq!(local_datetime(0, 0), "1970-01-01 00:00:00");
    assert_eq!(local_datetime(0, -3600), "1969-12-31 23:00:00");
    assert_eq!(local_datetime(951_782_400, 0), "2000-02-29 00:00:00");
    assert_eq!(
        local_datetime(1_798_206_300, 9 * 3600),
        "2026-12-25 22:45:00"
    );
}

/// 정산서는 사용자 문자열을 모두 이스케이프하고 외부 요청을 막는다.
#[test]
fn statement_escapes_and_blocks_requests() {
    let mut e = entry(1, "settled", "0.25", "0xnonce");
    e.project = "<img src=x onerror=alert(1)>".into();
    e.settle_tx = TX.into();
    let rows = export_rows(
        &[e, entry(2, "received", "3", TX)],
        &ExportFilter::default(),
    );
    let meta = StatementMeta {
        ko: true,
        account: "0xabc",
        account_label: "\"계정\"",
        chain: "Base",
        explorer_tx: "https://basescan.org/tx/",
        period: "2026-12",
        project: "",
        generated_ts: 0,
        pending: 2,
    };
    let html = statement_html(&rows, &meta, no_name, |_| 0);
    assert!(!html.contains("<img"));
    assert!(html.contains(&html_escape("<img src=x onerror=alert(1)>")));
    assert!(html.contains("&quot;계정&quot;"));
    assert!(html.contains("default-src 'none'"));
    assert!(!html.contains("<script"));
    assert!(html.contains(&format!("https://basescan.org/tx/{TX}")));
    assert!(html.contains("판매자 보고"));
    assert!(html.contains("+3"));
    assert!(html.contains("−0.25"));
    assert!(html.contains("결과를 아직 모르는 2건"));
}

#[test]
fn statement_renders_official_and_custom_agent_labels() {
    let mut desktop = entry(1, "settled", "0.1", "0xnonce1");
    desktop.agent = "claude-desktop".into();
    let mut cursor = entry(2, "settled", "0.2", "0xnonce2");
    cursor.agent = "cursor".into();
    let mut custom = entry(3, "settled", "0.3", "0xnonce3");
    custom.agent = "custom-research".into();
    let rows = export_rows(&[desktop, cursor, custom], &ExportFilter::default());
    let base = StatementMeta {
        ko: true,
        account: "0xabc",
        account_label: "",
        chain: "Base",
        explorer_tx: "https://basescan.org/tx/",
        period: "2026-12",
        project: "",
        generated_ts: 0,
        pending: 0,
    };
    let ko_html = statement_html(&rows, &base, no_name, |_| 0);
    assert!(ko_html.contains("Claude 데스크톱"));
    assert!(ko_html.contains("Cursor"));
    assert!(ko_html.contains("custom-research"));

    let en_meta = StatementMeta { ko: false, ..base };
    let en_html = statement_html(&rows, &en_meta, no_name, |_| 0);
    assert!(en_html.contains("Claude Desktop"));
    assert!(en_html.contains("Cursor"));
    assert!(en_html.contains("custom-research"));
}

/// 기호가 같아도 계약이 다르면 합계와 CSV 열에서 나뉘고, 앞선 열의 순서는 그대로다.
#[test]
fn registered_tokens_split_by_contract() {
    const A: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let token = |ts: u64, address: &str, amount: &str| {
        let mut e = entry(ts, "sent", amount, TX);
        e.token = "DAI".into();
        e.token_address = address.into();
        e
    };
    let list = [
        token(1, A, "1.000000000000000001"),
        token(2, B, "5"),
        token(3, A, "2"),
        entry(4, "sent", "3", TX),
    ];
    let rows = export_rows(&list, &ExportFilter::default());
    let totals = export_totals(&rows);
    let paid = |address: &str| &totals[&("DAI".to_string(), address.to_string())].1;
    assert_eq!(paid(A), "3.000000000000000001");
    assert_eq!(paid(B), "5");
    assert_eq!(totals.len(), 3);

    assert_eq!(CSV_HEADER[12], "unix_time");
    assert_eq!(CSV_HEADER[13], "token_address");
    let csv = export_csv(&rows, no_name, |_| 0);
    let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
    assert!(lines[1].ends_with(&format!(",submitted,1,{A},")));
    assert!(lines[4].ends_with(",submitted,4,,"));

    let html = statement_html(&rows, &plain_meta(), no_name, |_| 0);
    assert!(html.contains(A) && html.contains(B));
    // 등록 토큰은 입금을 기록하지 않으므로 받은 금액을 0으로 단정하지 않는다.
    assert!(!html.contains("받은 금액 · DAI"));
    assert_eq!(html.matches("받은 내역은 기록하지 않습니다").count(), 2);
}
