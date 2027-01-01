// Kura CLI 인자 파서·표시 포맷터·x402 JSON 가드 단위 테스트.

use crate::pay::fetch_succeeded;
use kura_mcp::fetch::FetchedBody;
use kura_mcp::flow::{X402Outcome, PAYMENT_CONFIRMED, PAYMENT_UNKNOWN};
use kura_mcp::i18n::Lang;
use kura_mcp::wallet::HistoryEntry;
use kura_mcp::x402::SettlementEvidence;

use crate::cli::{parse, Parsed};
use crate::format::{
    format_history_line, format_x402_outcome, history_tx_hash, rel_time, shorten, status_label,
    trim_zeros, x402_outcome_json, OutputStream,
};

/// 무응답(`PaidNoContent`)과 정산 실패 응답에서 `payment: "unknown"`, `paid: true`를 유지한다.
#[test]
fn unknown_and_settlement_failure_keep_paid_guard() {
    let no_content = x402_outcome_json(&X402Outcome::PaidNoContent {
        reason: "unknown".into(),
        notice: "정산됐을 수 있습니다".into(),
    });
    assert_eq!(no_content["paid"], true);
    assert_eq!(no_content["payment"], "unknown");
    assert_eq!(no_content["status"], "unknown");
    assert_eq!(no_content["notice"], "정산됐을 수 있습니다");

    let failed = x402_outcome_json(&X402Outcome::Paid {
        notice: String::new(),
        http_status: 402,
        evidence: SettlementEvidence::HttpRejected,
        amount: "0.03".into(),
        pay_to: "0xabc".into(),
        resource: "https://ex.com/a".into(),
        settlement: String::new(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: kura_mcp::fetch::FetchedBody::text("nope"),
    });
    assert_eq!(failed["paid"], true);
    assert_eq!(failed["payment"], "unknown");
    assert_eq!(failed["status"], "settlement_failed");
}

#[test]
fn parse_reads_subcommand_and_positionals() {
    let a = vec!["pay".into(), "0xabc".into(), "1.5".into()];
    match parse(&a) {
        Parsed::Run(c) => {
            assert_eq!(c.positionals, vec!["pay", "0xabc", "1.5"]);
            assert!(!c.json);
        }
        _ => panic!("Run 이어야 함"),
    }
}

#[test]
fn parse_value_opts_both_forms() {
    let a = vec![
        "pay".into(),
        "0xabc".into(),
        "1".into(),
        "--token".into(),
        "ETH".into(),
        "--memo=커피값".into(),
        "--project".into(),
        "port-report".into(),
    ];
    match parse(&a) {
        Parsed::Run(c) => {
            assert_eq!(c.opts.get("token").unwrap(), "ETH");
            assert_eq!(c.opts.get("memo").unwrap(), "커피값");
            assert_eq!(c.opts.get("project").unwrap(), "port-report");
            assert_eq!(c.positionals, vec!["pay", "0xabc", "1"]);
        }
        _ => panic!("Run 이어야 함"),
    }
}

#[test]
fn parse_json_flag_anywhere() {
    let a = vec!["balance".into(), "--json".into()];
    match parse(&a) {
        Parsed::Run(c) => assert!(c.json),
        _ => panic!("Run"),
    }
}

#[test]
fn parse_help_and_version_short_circuit() {
    assert!(matches!(parse(&["--help".into()]), Parsed::Help));
    assert!(matches!(parse(&["-h".into()]), Parsed::Help));
    assert!(matches!(parse(&["--version".into()]), Parsed::Version));
    assert!(matches!(parse(&["-V".into()]), Parsed::Version));
    assert!(matches!(
        parse(&["pay".into(), "--help".into()]),
        Parsed::Help
    ));
}

/// `--agent` 옵션이 공백·`=` 두 형식 모두 파싱되는지 검증한다.
#[test]
fn parse_agent_option_both_forms() {
    for a in [
        vec!["fetch".into(), "u".into(), "--agent".into(), "7".into()],
        vec!["fetch".into(), "u".into(), "--agent=7".into()],
    ] {
        match parse(&a) {
            Parsed::Run(c) => assert_eq!(c.opts.get("agent").map(String::as_str), Some("7")),
            _ => panic!("Run 이어야 한다: {a:?}"),
        }
    }
}

#[test]
fn parse_unknown_option_errors() {
    assert!(matches!(
        parse(&["status".into(), "--bogus".into()]),
        Parsed::Error(_)
    ));
    assert!(matches!(parse(&["--nope=1".into()]), Parsed::Error(_)));
}

#[test]
fn parse_missing_value_errors() {
    assert!(matches!(
        parse(&["pay".into(), "--token".into()]),
        Parsed::Error(_)
    ));
}

#[test]
fn parse_value_opt_rejects_dashed_next() {
    // `--`로 시작하는 다음 인자는 값 누락으로 거부하고 `--key=값`만 허용한다.
    let a = vec![
        "pay".into(),
        "a".into(),
        "1".into(),
        "--memo".into(),
        "--json".into(),
    ];
    assert!(matches!(parse(&a), Parsed::Error(_)));
    match parse(&["pay".into(), "a".into(), "1".into(), "--memo=--keep".into()]) {
        Parsed::Run(c) => assert_eq!(c.opts.get("memo").unwrap(), "--keep"),
        _ => panic!("Run"),
    }
}

#[test]
fn trim_zeros_amounts() {
    assert_eq!(trim_zeros("0.000000000000000000"), "0");
    assert_eq!(trim_zeros("0.000000"), "0");
    assert_eq!(trim_zeros("19.920000"), "19.92");
    assert_eq!(trim_zeros("1.50"), "1.5");
    assert_eq!(trim_zeros("100"), "100");
    assert_eq!(trim_zeros("0"), "0");
}

#[test]
fn shorten_addr() {
    assert_eq!(
        shorten("0x8b7ba5077d261739f5FeBB31B10167671e590161"),
        "0x8b7b…0161"
    );
    assert_eq!(shorten(""), "-");
    assert_eq!(shorten("short"), "short");
}

#[test]
fn rel_time_buckets() {
    assert_eq!(rel_time(1000, 1000, Lang::Ko), "방금");
    assert_eq!(rel_time(1000, 970, Lang::Ko), "방금");
    assert_eq!(rel_time(1000, 880, Lang::Ko), "2분 전");
    assert_eq!(rel_time(10_000, 2_800, Lang::Ko), "2시간 전");
    assert_eq!(rel_time(200_000, 27_200, Lang::Ko), "2일 전");
    assert_eq!(rel_time(1000, 2000, Lang::Ko), "방금");
    assert_eq!(rel_time(1000, 1000, Lang::En), "just now");
    assert_eq!(rel_time(1000, 880, Lang::En), "2m ago");
    assert_eq!(rel_time(10_000, 2_800, Lang::En), "2h ago");
    assert_eq!(rel_time(200_000, 27_200, Lang::En), "2d ago");
}

#[test]
fn status_ko_maps_known_and_passthrough() {
    assert_eq!(status_label("canceled", Lang::Ko), "결제 취소 · 나가지 않음");
    assert_eq!(status_label("canceled", Lang::En), "canceled · not paid");
    assert_eq!(status_label("sent", Lang::Ko), "보냄");
    assert_eq!(status_label("settled", Lang::Ko), "정산됨");
    assert_eq!(status_label("sent", Lang::En), "sent");
    assert_eq!(
        status_label("settle_failed", Lang::Ko),
        "정산 미확인(실패 보고)"
    );
    assert_eq!(
        status_label("settle_failed", Lang::En),
        "unconfirmed (reported failed)"
    );
    assert_eq!(status_label("weird", Lang::Ko), "weird");
    assert_eq!(status_label("weird", Lang::En), "weird");
}

/// `payment_state() == "unknown"`인 x402 결과의 일반 출력이 정산 실패로 단정하지 않고
/// 정산 미확인 상태와 재결제 금지 경고를 한/영 모두 안내하는지 검증한다.
#[test]
fn x402_unknown_plain_output_warns_without_claiming_failure() {
    let paid_unconfirmed = X402Outcome::Paid {
        notice: String::new(),
        http_status: 402,
        evidence: SettlementEvidence::HttpRejected,
        amount: "0.03".into(),
        pay_to: "0x8b7ba5077d261739f5FeBB31B10167671e590161".into(),
        resource: "https://ex.com/a".into(),
        settlement: String::new(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: FetchedBody::text("nope"),
    };
    assert!(!fetch_succeeded(&paid_unconfirmed));
    assert_eq!(paid_unconfirmed.payment_state(), PAYMENT_UNKNOWN);

    let ko = format_x402_outcome(&paid_unconfirmed, Lang::Ko);
    let ko_stderr: String = ko
        .iter()
        .filter(|(s, _)| *s == OutputStream::Stderr)
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let ko_all: String = ko
        .iter()
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !ko_all.contains("정산 실패"),
        "미확인 결과를 정산 실패로 단정함: {ko_all}"
    );
    assert!(ko_stderr.contains("HTTP 402"), "{ko_stderr}");
    assert!(ko_stderr.contains("확인하지 못했습니다"), "{ko_stderr}");
    assert!(ko_stderr.contains("다시 결제하지 말고"), "{ko_stderr}");
    assert!(ko_stderr.contains("내역"), "{ko_stderr}");

    let en = format_x402_outcome(&paid_unconfirmed, Lang::En);
    let en_stderr: String = en
        .iter()
        .filter(|(s, _)| *s == OutputStream::Stderr)
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let en_all: String = en
        .iter()
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !en_all.to_ascii_lowercase().contains("settlement failed"),
        "미확인 결과를 settlement failed로 단정함: {en_all}"
    );
    assert!(en_stderr.contains("HTTP 402"), "{en_stderr}");
    assert!(en_stderr.contains("couldn't be confirmed"), "{en_stderr}");
    assert!(en_stderr.contains("Do not pay again"), "{en_stderr}");
    assert!(en_stderr.contains("history"), "{en_stderr}");

    // 무응답(`PaidNoContent`) 역시 notice가 비어 있어도 정산 미확인·재결제 금지 경고를 출력한다.
    let no_content = X402Outcome::PaidNoContent {
        reason: "unknown".into(),
        notice: String::new(),
    };
    assert!(!fetch_succeeded(&no_content));
    assert_eq!(no_content.payment_state(), PAYMENT_UNKNOWN);
    for (lang, expect) in [
        (Lang::Ko, "다시 결제하지 말고"),
        (Lang::En, "Do not pay again"),
    ] {
        let lines = format_x402_outcome(&no_content, lang);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, OutputStream::Stderr);
        assert!(lines[0].1.contains(expect), "{}", lines[0].1);
    }

    let paid_ok = X402Outcome::Paid {
        notice: String::new(),
        http_status: 200,
        evidence: SettlementEvidence::Verified {
            tx: format!("0x{}", "ab".repeat(32)),
        },
        amount: "0.03".into(),
        pay_to: "0x8b7ba5077d261739f5FeBB31B10167671e590161".into(),
        resource: "https://ex.com/a".into(),
        settlement: String::new(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: FetchedBody::text("ok"),
    };
    assert!(fetch_succeeded(&paid_ok));
    assert_eq!(paid_ok.payment_state(), PAYMENT_CONFIRMED);
    let ok_ko = format_x402_outcome(&paid_ok, Lang::Ko);
    assert!(ok_ko.iter().all(|(s, _)| *s == OutputStream::Stdout));
    assert!(ok_ko[0].1.starts_with("✓ 결제 완료"), "{}", ok_ko[0].1);
}

fn sample_history(status: &str, detail: &str, settle_tx: &str) -> HistoryEntry {
    HistoryEntry {
        ts: 1_000,
        token: "USDC".into(),
        to: "0x8b7ba5077d261739f5FeBB31B10167671e590161".into(),
        amount: "0.05".into(),
        status: status.into(),
        detail: detail.into(),
        settle_tx: settle_tx.into(),
        ..Default::default()
    }
}

/// CLI 거래 내역 tx 해시 선택이 GUI `HistoryScreen.tsx`의 `rowFacts` 규칙과 일치하는지 검증한다.
#[test]
fn history_tx_hash_and_line_match_gui_rules() {
    let tx = "0x1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff";
    let nonce = "0xaaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999";

    // detail을 tx 해시로 사용하는 상태들.
    for st in ["sent", "unknown", "reverted", "received"] {
        let e = sample_history(st, tx, "");
        assert_eq!(history_tx_hash(&e), Some(tx), "status={st}");
        let line = format_history_line(&e, 1_000, Lang::Ko);
        assert!(line.contains("·  tx 0x1111…ffff"), "status={st}: {line}");
    }

    // `received`의 컨트랙트 내부 입금 등 detail이 비어 있으면 tx를 표시하지 않는다.
    let empty_received = sample_history("received", "", "");
    assert_eq!(history_tx_hash(&empty_received), None);
    assert!(!format_history_line(&empty_received, 1_000, Lang::Ko).contains("·  tx "));

    // `settled`는 `settle_tx`가 있을 때만 tx로 표시하고, 없으면 `detail`(nonce)로 폴백하지 않는다.
    let settled_with_tx = sample_history("settled", nonce, tx);
    assert_eq!(history_tx_hash(&settled_with_tx), Some(tx));
    let line = format_history_line(&settled_with_tx, 1_000, Lang::Ko);
    assert!(line.contains("·  tx 0x1111…ffff"), "{line}");
    assert!(!line.contains("0xaaaa"), "{line}");

    let settled_without_tx = sample_history("settled", nonce, "");
    assert_eq!(history_tx_hash(&settled_without_tx), None);
    let line = format_history_line(&settled_without_tx, 1_000, Lang::Ko);
    assert!(!line.contains("·  tx "), "{line}");
    assert!(!line.contains("0xaaaa"), "{line}");

    // 기호가 같은 등록 토큰은 계약 주소로 구분하고 USDC·ETH 줄은 그대로 둔다.
    let mut token = sample_history("sent", tx, "");
    assert!(!format_history_line(&token, 1_000, Lang::Ko).contains("토큰 계약"));
    token.token = "DAI".into();
    token.token_address = "0x6666666666666666666666666666666666666666".into();
    let line = format_history_line(&token, 1_000, Lang::Ko);
    assert!(line.contains("·  토큰 계약 0x6666…6666  ·  tx "), "{line}");
    let line = format_history_line(&token, 1_000, Lang::En);
    assert!(line.contains("·  token contract 0x6666…6666"), "{line}");

    // 금고 충전(본인 수령)·입금·관리 작업 표시 규칙을 검증한다.
    let mut pull = sample_history("sent", tx, "");
    pull.from = pull.to.clone();
    pull.vault_action = "vault_pull".into();
    pull.vault_address = "0x5555555555555555555555555555555555555555".into();
    let pull_line = format_history_line(&pull, 1_000, Lang::Ko);
    assert!(pull_line.contains("금고 충전") && pull_line.contains("← 0x5555…5555"), "{pull_line}");

    let mut pause = sample_history("sent", tx, "");
    pause.token = "VAULT".into();
    pause.amount = "0".into();
    pause.vault_action = "vault_pause".into();
    pause.vault_address = "0x5555555555555555555555555555555555555555".into();
    let pause_line = format_history_line(&pause, 1_000, Lang::Ko);
    assert!(pause_line.contains("금고 정지") && !pause_line.contains("VAULT 0"), "{pause_line}");

    // 서명 대기·만료·차단·실패·정산 실패는 nonce나 부가 문자열을 tx로 표시하지 않는다.
    for st in [
        "signed",
        "expired",
        "canceled",
        "blocked",
        "failed",
        "settle_failed",
    ] {
        let e = sample_history(st, nonce, tx);
        assert_eq!(history_tx_hash(&e), None, "status={st}");
        let line = format_history_line(&e, 1_000, Lang::Ko);
        assert!(!line.contains("·  tx "), "status={st}: {line}");
        assert!(!line.contains("0xaaaa"), "status={st}: {line}");
    }

    // 비ASCII·비정상 해시 문자열이 들어와도 panic 없이 tx 표시를 생략한다.
    let bad_utf8 = "가나다라마바사아자차카타파하";
    assert_eq!(shorten(bad_utf8), "가나다라마바…카타파하");
    let mut odd = sample_history("settled", nonce, bad_utf8);
    odd.to = bad_utf8.into();
    assert_eq!(history_tx_hash(&odd), None);
    let line = format_history_line(&odd, 1_000, Lang::Ko);
    assert!(!line.contains("·  tx "), "{line}");
    assert!(line.contains("가나다라마바…카타파하"), "{line}");
}

#[test]
fn unverified_keeps_content_and_warns_on_stderr() {
    let mut out = X402Outcome::Paid {
        notice: "save warning".into(),
        http_status: 200,
        evidence: SettlementEvidence::Unverified,
        amount: "0.01".into(),
        pay_to: "0xabc".into(),
        resource: "https://example.com".into(),
        settlement: "invalid".into(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: FetchedBody::text("article"),
    };
    assert!(fetch_succeeded(&out));
    let json = crate::format::x402_json(&out, None, "lookup note");
    assert_eq!(json["payment"], "unknown");
    assert_eq!(json["paid"], true);
    assert_eq!(json["status"], "settlement_unverified");
    assert_eq!(json["body"], "article");
    assert_eq!(json["agent_lookup_note"], "lookup note");
    assert!(json["notice"]
        .as_str()
        .unwrap()
        .starts_with("save warning\n"));
    for (lang, warning, proof) in [
        (Lang::Ko, "다시 결제하지 말고", "정산 증빙"),
        (
            Lang::En,
            "Do not pay again",
            "settlement could not be verified",
        ),
    ] {
        let lines = format_x402_outcome(&out, lang);
        let stream = |target| {
            lines
                .iter()
                .filter(|(s, _)| *s == target)
                .map(|(_, line)| line.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let stdout = stream(OutputStream::Stdout);
        let stderr = stream(OutputStream::Stderr);
        assert!(stdout.contains("HTTP 200") && stdout.contains("article"));
        assert!(!stdout.contains('✓') && !stdout.contains(warning) && !stdout.contains("invalid"));
        assert!(stderr.contains(proof) && stderr.contains(warning));
        assert!(stderr.starts_with("save warning\n"));
    }
    if let X402Outcome::Paid { evidence, .. } = &mut out {
        *evidence = SettlementEvidence::Failed { tx: String::new() };
    }
    assert!(!fetch_succeeded(&out));
    assert_eq!(out.to_json()["status"], "settlement_failed");
}

#[test]
fn pending_exit_code_follows_http_and_stderr_tracks_the_transaction() {
    let tx = format!("0x{}", "ab".repeat(32));
    let link = format!("https://basescan.org/tx/{tx}");
    for http_status in [200, 202, 299, 300, 402, 503] {
        let out = X402Outcome::Paid {
            notice: String::new(),
            http_status,
            evidence: SettlementEvidence::Pending { tx: tx.clone() },
            amount: "0.01".into(),
            pay_to: "0xabc".into(),
            resource: "https://example.com".into(),
            settlement: "raw".into(),
            settlement_tx: tx.clone(),
            settlement_explorer: link.clone(),
            body: FetchedBody::text("content"),
        };
        assert_eq!(fetch_succeeded(&out), http_status < 300);
        let json = crate::format::x402_json(&out, None, "");
        assert_eq!(json["status"], "settlement_pending");
        assert_eq!(json["payment"], "unknown");
        assert_eq!(json["paid"], true);
        assert_eq!(json["body"], "content");
        assert_eq!(json["settlement_tx"], tx);
        assert_eq!(json["settlement_explorer"], link);
        for (lang, warning, pending) in [
            (Lang::Ko, "다시 결제하지 말고", "온체인 정산"),
            (
                Lang::En,
                "Do not pay again",
                "not yet confirmed settlement on-chain",
            ),
        ] {
            let lines = format_x402_outcome(&out, lang);
            let stderr = crate::format::format_x402_notice(&out, lang);
            assert!(stderr.contains(&tx) && stderr.contains(&format!("HTTP {http_status}")));
            assert!(stderr.contains(warning) && stderr.contains(pending));
            assert!(lines.contains(&(OutputStream::Stderr, stderr)));
            assert!(lines
                .iter()
                .any(|(s, l)| *s == OutputStream::Stdout && l.contains("content")));
            assert!(lines.iter().any(|(_, l)| l.contains(&link)));
            assert!(lines
                .iter()
                .all(|(_, l)| !l.contains('✓') && !l.contains("settlement_failed")));
        }
    }
}

fn cached(text: &str) -> X402Outcome {
    X402Outcome::Cached {
        saved: "0.25".into(),
        pay_to: "0x209693bc6afc0c5328ba36faf03c514ef312287c".into(),
        resource: "https://seller.example/tide".into(),
        http_status: 200,
        cached_at: 1_000,
        expires_at: 4_600,
        body: FetchedBody {
            text: text.into(),
            content_type: "application/json".into(),
            bytes: text.len(),
            ..FetchedBody::default()
        },
    }
}

#[test]
fn parse_fresh_flag_and_project_value() {
    let a: Vec<String> = [
        "fetch",
        "https://x.example",
        "--fresh",
        "--project",
        "port report",
    ]
    .map(String::from)
    .into();
    match parse(&a) {
        Parsed::Run(c) => {
            assert!(c.flags.contains("fresh"));
            assert_eq!(
                c.opts.get("project").map(String::as_str),
                Some("port report")
            );
            assert_eq!(c.positionals, ["fetch", "https://x.example"]);
        }
        _ => panic!("parse failed"),
    }
    assert!(matches!(
        parse(&["fetch".into(), "--fresh=1".into()]),
        Parsed::Error(_)
    ));
    assert!(matches!(
        parse(&["fetch".into(), "--project".into()]),
        Parsed::Error(_)
    ));
}

#[test]
fn cached_result_is_success_without_payment() {
    let out = cached("{\"tide\":1}");
    assert!(fetch_succeeded(&out));
    let json = x402_outcome_json(&out);
    assert_eq!(json["status"], "cached");
    assert_eq!(json["cached"], true);
    assert_eq!(json["paid"], false);
    assert_eq!(json["payment"], "none");
    assert_eq!(json["saved"], "0.25");
    assert_eq!(json["asset"], "USDC");
    assert_eq!(json["cached_at"], 1_000);
    assert_eq!(json["expires_at"], 4_600);
    assert_eq!(json["body"], "{\"tide\":1}");
    assert_eq!(json["content_type"], "application/json");
}

#[test]
fn cached_lines_show_savings_and_how_to_refresh() {
    use crate::cached::{cached_lines, CachedView};
    let X402Outcome::Cached { body, .. } = cached("{}") else {
        unreachable!()
    };
    let view = CachedView {
        saved: "0.25",
        pay_to: "0x209693bc6afc0c5328ba36faf03c514ef312287c",
        resource: "https://seller.example/tide",
        cached_at: 1_000,
        expires_at: 4_600,
        body: &body,
    };
    let en = cached_lines(&view, 1_000, Lang::En);
    assert!(en.iter().all(|(s, _)| *s == OutputStream::Stdout));
    assert!(en[0].1.contains("saved 0.25 USDC"));
    assert!(en[1].1.contains("--fresh") && en[1].1.contains("1h"));
    assert_eq!(en[2].1, "\n{}");
    let ko = cached_lines(&view, 4_590, Lang::Ko);
    assert!(ko[0].1.contains("0.25 USDC 아낌"));
    assert!(ko[1].1.contains("1분 안"));
    let shown = format_x402_outcome(&cached("{}"), Lang::En);
    assert_eq!(shown.len(), 3);
}

#[test]
fn parse_services_options_category_all_and_json() {
    let args: Vec<String> = ["services", "--category", "search", "--all", "--json"]
        .map(String::from)
        .into();
    match parse(&args) {
        Parsed::Run(c) => {
            assert_eq!(c.positionals, ["services"]);
            assert_eq!(c.opts.get("category").map(String::as_str), Some("search"));
            assert!(c.flags.contains("all"));
            assert!(c.json);
        }
        _ => panic!("Run 이어야 함"),
    }
    match parse(&["services".into(), "--category=llm".into()]) {
        Parsed::Run(c) => assert_eq!(c.opts.get("category").map(String::as_str), Some("llm")),
        _ => panic!("Run 이어야 함"),
    }
    assert!(matches!(
        parse(&["services".into(), "--all=1".into()]),
        Parsed::Error(_)
    ));
    assert!(matches!(
        parse(&["services".into(), "--category".into()]),
        Parsed::Error(_)
    ));
}

#[test]
fn services_query_json_and_bilingual_format_work() {
    use crate::format::format_services;
    use crate::services::{query_services_in, services_json};
    use kura_mcp::chain::{BASE_MAINNET, BASE_SEPOLIA};
    use kura_mcp::policy::{
        append_custom_service, custom_services_path, CustomServiceInput, BASE_MAINNET_ID,
    };

    let (mainnet, _) = query_services_in(None, None, false, BASE_MAINNET, Lang::Ko).unwrap();
    assert_eq!(mainnet.len(), 6);

    let (sepolia, _) = query_services_in(None, None, false, BASE_SEPOLIA, Lang::En).unwrap();
    assert!(sepolia.is_empty());

    let (all, all_cats) = query_services_in(None, None, true, BASE_SEPOLIA, Lang::Ko).unwrap();
    assert_eq!(all.len(), 6);

    let (search, _) = query_services_in(None, Some(" SEARCH "), false, BASE_MAINNET, Lang::En).unwrap();
    assert_eq!(search.len(), 1);
    assert_eq!(search[0].id, "exa-search");

    let err_ko = query_services_in(None, Some("bogus"), false, BASE_MAINNET, Lang::Ko).unwrap_err();
    assert!(err_ko.contains("알 수 없는 카테고리") && err_ko.contains("search"));
    let err_en = query_services_in(None, Some("bogus"), false, BASE_MAINNET, Lang::En).unwrap_err();
    assert!(err_en.contains("Unknown category") && err_en.contains("search"));

    let json = serde_json::to_value(services_json(&all, all_cats, BASE_SEPOLIA, true)).unwrap();
    let mcp_json = serde_json::to_value(
        kura_mcp::catalog::list_services_response_in(None, None, true, BASE_SEPOLIA).unwrap(),
    )
    .unwrap();
    assert_eq!(json, mcp_json, "CLI --json 과 MCP list_services 스키마가 일치해야 한다");
    assert_eq!(json["chain_id"], 84_532);
    assert_eq!(json["network"], "base-sepolia");
    assert_eq!(json["all_networks"], true);
    assert_eq!(json["verified_at"], "2026-12-23");
    assert_eq!(json["notice"], kura_mcp::catalog::SERVICES_NOTICE);
    let items = json["services"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert!(items[0]["sample_body"].is_object());
    assert!(items[0]["summary"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(items[0]["note"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(items[0].get("summary_ko").is_none());
    assert!(items[0].get("custom").is_none());
    let weather_item = items
        .iter()
        .find(|s| s["id"] == "weatherxm-current")
        .unwrap();
    assert!(weather_item.get("sample_body").is_none());

    // 사용자 추가 서비스 파일이 있으면 CLI·JSON 응답에 함께 포함된다.
    let tmp = std::env::temp_dir().join(format!("kura-cli-custom-svc-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let mut records = Vec::new();
    append_custom_service(
        &mut records,
        CustomServiceInput {
            name: "My Oracle".into(),
            url: "https://oracle.example.com/v1/price".into(),
            category: "data".into(),
            chain_id: BASE_MAINNET_ID,
            approx_usdc: "0.002".into(),
            summary: "Price feed".into(),
            docs_url: "".into(),
        },
    )
    .unwrap();
    std::fs::write(
        custom_services_path(&tmp),
        serde_json::to_vec_pretty(&records).unwrap(),
    )
    .unwrap();
    let (with_custom, custom_cats) =
        query_services_in(Some(&tmp), Some("data"), false, BASE_MAINNET, Lang::Ko).unwrap();
    assert_eq!(with_custom.len(), 2);
    let custom_json =
        serde_json::to_value(services_json(&with_custom, custom_cats, BASE_MAINNET, false)).unwrap();
    assert_eq!(custom_json["services"][1]["custom"], true);
    let custom_ko = format_services(&with_custom, BASE_MAINNET.chain_id, false, Lang::Ko);
    assert!(custom_ko.contains("My Oracle") && custom_ko.contains("내 서비스"));
    let _ = std::fs::remove_dir_all(&tmp);

    let ko = format_services(&search, BASE_MAINNET.chain_id, false, Lang::Ko);
    assert!(ko.contains("Base 메인넷"));
    assert!(ko.contains("Exa Search"));
    assert!(ko.contains("https://api.exa.ai/search"));
    assert!(ko.contains("자동 신뢰"));

    let en = format_services(&sepolia, BASE_SEPOLIA.chain_id, false, Lang::En);
    assert!(en.contains("Base Testnet"));
    assert!(en.contains("--all"));
    assert!(en.contains("auto-trusted"));

    let empty_ko = format_services(&[], BASE_MAINNET.chain_id, false, Lang::Ko);
    assert!(empty_ko.contains("--all"));
    let empty_en = format_services(&[], BASE_MAINNET.chain_id, false, Lang::En);
    assert!(empty_en.contains("--all"));
}
