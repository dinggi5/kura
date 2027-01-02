// 거래 한도 파싱·선예약 영속화·1회 환불·장부 판정 단위 테스트.

use super::storage::judge_spend;
use super::*;
use std::fs;

// 오버플로를 유발하는 거대 금액을 거부하고 경계값(77자리) 이내만 허용한다.
#[test]
fn huge_amounts_are_refused_not_wrapped() {
    let wrap = "1809251394333065553493296640760748560207343510400633813116524750123642650625";
    assert!(parse_usdc_nonneg(wrap, 6).is_err());
    assert!(parse_eth_nonneg(wrap).is_err());
    assert!(parse_usdc_nonneg(&format!("{wrap}.5"), 6).is_err());
    let edge = "9".repeat(71);
    assert_eq!(
        parse_usdc_nonneg(&edge, 6).unwrap().to_string(),
        format!("{edge}000000")
    );
    assert!(parse_usdc_nonneg(&format!("{edge}9"), 6).is_err());
    assert_eq!(
        parse_usdc_nonneg(&format!("{}1.5", "0".repeat(90)), 6).unwrap(),
        U256::from(1_500_000u64)
    );
}

// 숫자 없는 입력, 구분자, 지수·16진 표기를 거부한다.
#[test]
fn digitless_input_is_not_zero() {
    for s in [
        ".", "_", "-", "+", "", " . ", "1_000", "1e3", "1.2.3", "0x10",
    ] {
        assert!(parse_usdc_nonneg(s, 6).is_err(), "usdc {s:?}");
        assert!(parse_eth_nonneg(s).is_err(), "eth {s:?}");
    }
    assert!(parse_limit_usdc(".", 6, true).is_err());
    assert_eq!(parse_limit_usdc("0", 6, true).unwrap(), U256::ZERO);
    assert!(parse_limit_usdc("0", 6, false).is_err());
    assert!(parse_limit_usdc("0.00", 6, false).is_err());
    assert_eq!(parse_limit_eth("0", true).unwrap(), U256::ZERO);
    assert!(parse_limit_eth("0", false).is_err());
    assert!(parse_limit_eth("0.0", false).is_err());
    assert_eq!(parse_usdc_nonneg(".5", 6).unwrap(), U256::from(500_000u64));
    assert_eq!(
        parse_usdc_nonneg("1.", 6).unwrap(),
        U256::from(1_000_000u64)
    );
    assert_eq!(parse_usdc_nonneg("0", 6).unwrap(), U256::ZERO);
    assert!(parse_usdc_nonneg("-1", 6).is_err());
    assert!(parse_usdc_nonneg("+1", 6).is_err());
    assert!(parse_eth_nonneg("+0.5").is_err());
}

// 장부 영속화 실패 시 롤백 및 기존 장부 보존을 검증한다.
#[test]
fn reservation_commit_failures_leave_old_ledger() {
    use crate::store::fault::{next, Fail};
    let dir = crate::store::test_dir::use_temp("resv");
    let path = dir.0.join("spend.json");
    crate::store::write_atomic(&path, b"before").unwrap();
    next(Fail::NotDurable);
    assert!(commit_reservation(&path, Some("before"), "after").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "before");
    next(Fail::NotWritten);
    assert!(commit_reservation(&path, Some("before"), "after").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "before");
    assert!(commit_reservation(&path, Some("before"), "after").is_ok());
    assert_eq!(fs::read_to_string(&path).unwrap(), "after");
}

// 동일 키·다른 날·빈 키에 대해 1회 환불 보장을 검증한다.
#[test]
fn refund_once_per_record() {
    let mut s = judge_spend(None, None, 7).unwrap();
    let owner = WalletOwner::parse("0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
    let one = U256::from(1_000_000u64);
    ledger::apply_reserve(&mut s, &owner, 7, true, one * U256::from(5)).unwrap();
    let refund = |s: &mut SpendFileV2, day, key: &str| {
        ledger::apply_refund_once(s, &owner, day, key, true, one, false).unwrap()
    };
    assert!(refund(&mut s, 7, "id-a"));
    assert!(!refund(&mut s, 7, "id-a"));
    assert_eq!(s.by_owner[owner.as_str()].usdc, "4000000");
    assert!(!refund(&mut s, 6, "id-b"));
    assert!(!refund(&mut s, 7, ""));
    assert!(refund(&mut s, 7, "id-b"));
    assert_eq!(s.by_owner[owner.as_str()].usdc, "3000000");
    ledger::apply_reserve(&mut s, &owner, 8, true, one).unwrap();
    assert!(s.by_owner[owner.as_str()].refunded.is_empty());
    assert!(!serde_json::to_string(&s).unwrap().contains("refunded"));
}

fn legacy_total(file: SpendFileV2) -> String {
    file.legacy_floor.map_or("0".into(), |f| f.usdc)
}

// 손상된 장부는 오늘 파일일 때만 차단하고 어제 이전 파일은 새 날로 초기화한다.
#[test]
fn unreadable_ledger_blocks_only_today() {
    let today = 20_000;
    let ok = |day: u64| {
        Some(Ok(format!(
            r#"{{"day":{day},"usdc":"19000000","eth":"0"}}"#
        )))
    };
    assert_eq!(
        legacy_total(judge_spend(ok(today), Some(today), today).unwrap()),
        "19000000"
    );
    assert_eq!(
        legacy_total(judge_spend(ok(today - 1), Some(today - 1), today).unwrap()),
        "0"
    );
    assert_eq!(legacy_total(judge_spend(None, None, today).unwrap()), "0");
    assert!(judge_spend(Some(Ok("{깨짐".into())), Some(today), today).is_none());
    assert!(judge_spend(Some(Err(())), Some(today), today).is_none());
    assert!(judge_spend(Some(Err(())), None, today).is_none());
    assert_eq!(
        legacy_total(judge_spend(Some(Ok("{깨짐".into())), Some(today - 1), today).unwrap()),
        "0"
    );
}

// 비숫자·빈 금액 필드가 있는 오늘 장부를 손상으로 거부한다.
#[test]
fn ledger_with_bad_amount_blocks() {
    let today = 20_000;
    let with = |usdc: &str, eth: &str| {
        Some(Ok(format!(
            r#"{{"day":{today},"usdc":"{usdc}","eth":"{eth}"}}"#
        )))
    };
    assert!(judge_spend(with("abc", "0"), Some(today), today).is_none());
    assert!(judge_spend(with("0", "1.5"), Some(today), today).is_none());
    assert!(judge_spend(with("-1", "0"), Some(today), today).is_none());
    assert!(judge_spend(with("", "0"), Some(today), today).is_none());
    assert!(judge_spend(with("0", ""), Some(today), today).is_none());
    assert_eq!(
        legacy_total(judge_spend(with("abc", "0"), Some(today - 1), today).unwrap()),
        "0"
    );
}

// 단일 한도 초과 요청을 거부한다.
#[test]
fn enforce_caps_rejects_over_single() {
    let r = enforce_caps(
        U256::from(6_000_000u64),
        U256::from(5_000_000u64),
        U256::ZERO,
        U256::from(20_000_000u64),
        "USDC",
        6,
    );
    assert!(r.is_err());
}

// 단일 한도 이내라도 일일 누적 초과 요청을 거부한다.
#[test]
fn enforce_caps_rejects_over_daily() {
    let r = enforce_caps(
        U256::from(4_000_000u64),
        U256::from(5_000_000u64),
        U256::from(18_000_000u64),
        U256::from(20_000_000u64),
        "USDC",
        6,
    );
    assert!(r.is_err());
}

// 한도 0은 테스트넷에서 무제한으로 처리하고 메인넷 정책에서는 차단한다.
#[test]
fn enforce_caps_zero_means_unlimited_only_when_allowed() {
    let r = enforce_caps(
        U256::from(999_000_000u64),
        U256::ZERO,
        U256::from(500_000_000u64),
        U256::ZERO,
        "USDC",
        6,
    );
    assert!(r.is_ok());
    assert!(enforce_caps_with_policy(
        U256::from(1_000_000u64),
        U256::ZERO,
        U256::ZERO,
        U256::from(20_000_000u64),
        "USDC",
        6,
        false,
    )
    .is_err());
    assert!(enforce_caps_with_policy(
        U256::from(1_000_000u64),
        U256::from(5_000_000u64),
        U256::ZERO,
        U256::ZERO,
        "USDC",
        6,
        false,
    )
    .is_err());
}

// 토큰 자릿수를 초과한 소수는 절삭하지 않고 거부한다.
#[test]
fn excess_decimals_rejected_not_truncated() {
    assert!(parse_usdc_nonneg("0.0000001", 6).is_err());
    assert!(parse_usdc_nonneg("1.1234567", 6).is_err());
    assert!(parse_eth_nonneg("0.0000000000000000001").is_err());
    assert_eq!(
        parse_usdc_nonneg("1.123456", 6).unwrap(),
        U256::from(1_123_456u64)
    );
    assert_eq!(
        parse_usdc_nonneg("1.1000000", 6).unwrap(),
        U256::from(1_100_000u64)
    );
    assert_eq!(parse_usdc_nonneg("5", 6).unwrap(), U256::from(5_000_000u64));
}

// 단일·일일 한도 이내 요청은 통과한다.
#[test]
fn enforce_caps_allows_within_limits() {
    let r = enforce_caps(
        U256::from(2_000_000u64),
        U256::from(5_000_000u64),
        U256::from(10_000_000u64),
        U256::from(20_000_000u64),
        "USDC",
        6,
    );
    assert!(r.is_ok());
}

// 음수 USDC 금액·한도를 거부한다.
#[test]
fn parse_usdc_rejects_negative() {
    assert!(parse_usdc_nonneg("-1", 6).is_err());
    assert!(parse_usdc_nonneg("-0.000001", 6).is_err());
    assert!(parse_usdc_nonneg("  -5  ", 6).is_err());
    assert_eq!(
        parse_usdc_nonneg("1.5", 6).unwrap(),
        U256::from(1_500_000u64)
    );
    assert_eq!(parse_usdc_nonneg("0", 6).unwrap(), U256::ZERO);
}

// 음수 ETH 금액·한도를 거부한다.
#[test]
fn parse_eth_rejects_negative() {
    assert!(parse_eth_nonneg("-1").is_err());
    assert!(parse_eth_nonneg("-.1").is_err());
    assert!(parse_eth_nonneg("0.05").unwrap() > U256::ZERO);
    assert_eq!(parse_eth_nonneg("0").unwrap(), U256::ZERO);
}
