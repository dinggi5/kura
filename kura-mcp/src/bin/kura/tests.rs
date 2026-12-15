// Kura CLI 인자 파서·표시 포맷터·x402 JSON 가드 단위 테스트.

use kura_mcp::flow::X402Outcome;
use kura_mcp::i18n::Lang;

use crate::cli::{parse, Parsed};
use crate::format::{rel_time, shorten, status_label, trim_zeros, x402_outcome_json};

/// 무응답(`PaidNoContent`)과 정산 실패 응답에서 `payment: "unknown"`, `paid: true`를 유지한다.
#[test]
fn unknown_and_settlement_failure_keep_paid_guard() {
    let no_content = x402_outcome_json(&X402Outcome::PaidNoContent {
        reason: "unknown".into(),
        notice: "정산됐을 수 있어요".into(),
    });
    assert_eq!(no_content["paid"], true);
    assert_eq!(no_content["payment"], "unknown");
    assert_eq!(no_content["status"], "unknown");
    assert_eq!(no_content["notice"], "정산됐을 수 있어요");

    let failed = x402_outcome_json(&X402Outcome::Paid {
        notice: String::new(),
        http_status: 402,
        ok: false,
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
    ];
    match parse(&a) {
        Parsed::Run(c) => {
            assert_eq!(c.opts.get("token").unwrap(), "ETH");
            assert_eq!(c.opts.get("memo").unwrap(), "커피값");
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
    assert_eq!(status_label("sent", Lang::Ko), "보냄");
    assert_eq!(status_label("settled", Lang::Ko), "정산됨");
    assert_eq!(status_label("sent", Lang::En), "sent");
    assert_eq!(status_label("settle_failed", Lang::En), "settlement failed");
    assert_eq!(status_label("weird", Lang::Ko), "weird");
    assert_eq!(status_label("weird", Lang::En), "weird");
}
