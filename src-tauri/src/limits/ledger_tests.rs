use super::*;
use serde_json::json;

const A: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const TODAY: u64 = 20_000;

fn owners() -> (WalletOwner, WalletOwner) {
    (
        WalletOwner::parse(A).unwrap(),
        WalletOwner::parse(B).unwrap(),
    )
}

fn empty() -> SpendFileV2 {
    parse_spend_file(r#"{"v":2,"by_owner":{}}"#, TODAY).unwrap()
}

fn legacy(day: u64, usdc: &str, eth: &str) -> String {
    json!({"day":day, "usdc":usdc, "eth":eth}).to_string()
}

fn totals(file: &SpendFileV2, owner: &WalletOwner, day: u64, usdc: u64, eth: u64) {
    assert_eq!(
        effective_today_totals(file, owner, day).unwrap(),
        (U256::from(usdc), U256::from(eth))
    );
}

#[test]
fn legacy_expired_and_zero_spend_start_empty() {
    for raw in [legacy(TODAY - 1, "7", "8"), legacy(TODAY, "00", "0")] {
        let file = parse_spend_file(&raw, TODAY).unwrap();
        assert_eq!(
            serde_json::to_value(file).unwrap(),
            json!({"v":2,"by_owner":{}})
        );
    }
}

#[test]
fn legacy_today_applies_to_every_owner_until_midnight() {
    let (a, b) = owners();
    for (usdc, eth) in [(7, 0), (0, 8), (7, 8)] {
        let raw = json!({
            "day":TODAY, "usdc":format!("00{usdc}"), "eth":eth.to_string(), "refunded":["old"]
        });
        let file = parse_spend_file(&raw.to_string(), TODAY).unwrap();
        assert!(file.by_owner.is_empty());
        let floor = file.legacy_floor.as_ref().unwrap();
        assert_eq!(floor.usdc, usdc.to_string());
        assert_eq!(floor.eth, eth.to_string());
        totals(&file, &a, TODAY, usdc, eth);
        totals(&file, &b, TODAY, usdc, eth);
        totals(&file, &a, TODAY + 1, 0, 0);
        let saved = serde_json::to_string(&file).unwrap();
        assert_eq!(parse_spend_file(&saved, TODAY).unwrap(), file);
        assert_eq!(parse_spend_file(&saved, TODAY + 1).unwrap(), empty());
    }
}

#[test]
fn rejects_unknown_mixed_and_incomplete_schemas() {
    for raw in [
        "{",
        "null",
        "[]",
        "{}",
        "42",
        r#"{"day":1,"usdc":"0"}"#,
        r#"{"day":"1","usdc":"0","eth":"0"}"#,
        r#"{"day":1,"usdc":"0","eth":"0","by_owner":{}}"#,
        r#"{"v":1,"day":1,"usdc":"0","eth":"0"}"#,
        r#"{"v":2,"day":1,"usdc":"0","eth":"0","by_owner":{}}"#,
        r#"{"v":2}"#,
        r#"{"v":2,"by_owner":null}"#,
        r#"{"v":2,"by_owner":[]}"#,
        r#"{"v":3,"by_owner":{}}"#,
        r#"{"v":"2","by_owner":{}}"#,
        r#"{"v":2,"by_owner":{},"legacy_floor":null}"#,
        r#"{"v":2,"by_owner":{},"legacy_floor":{}}"#,
        r#"{"v":2,"by_owner":{},"v":2}"#,
    ] {
        assert!(parse_spend_file(raw, TODAY).is_err(), "{raw}");
    }
    for entry in [
        json!([1, "0", "0"]),
        json!({"day":1,"usdc":"0","eth":"1","refunded":[3]}),
    ] {
        let raw = json!({"v":2, "by_owner":{(A): entry}});
        assert!(parse_spend_file(&raw.to_string(), TODAY).is_err());
    }
}

#[test]
fn rejects_corrupt_numbers_even_before_expiration() {
    for bad in [
        "",
        " ",
        " 0",
        "0x10",
        "1_0",
        "+1",
        "-1",
        "1.5",
        "1e4",
        "xyz",
        &format!("{}0", U256::MAX),
    ] {
        for (u, e) in [(bad, "0"), ("0", bad)] {
            let entry = json!({"day":TODAY - 1, "usdc":u, "eth":e});
            for raw in [
                entry.clone(),
                json!({"v":2,"by_owner":{(A):entry}}),
                json!({"v":2,"by_owner":{},"legacy_floor":entry}),
            ] {
                assert!(parse_spend_file(&raw.to_string(), TODAY).is_err(), "{raw}");
            }
        }
    }
    let raw = json!({"day":TODAY, "usdc":0, "eth":"0"});
    assert!(parse_spend_file(&raw.to_string(), TODAY).is_err());
}

#[test]
fn rejects_future_days_in_any_owner_or_floor() {
    let (a, b) = owners();
    let future = json!({"day":TODAY+1, "usdc":"0", "eth":"0"});
    for raw in [
        future.clone(),
        json!({"v":2, "by_owner":{(A):future}}),
        json!({"v":2, "by_owner":{}, "legacy_floor":future}),
    ] {
        assert!(parse_spend_file(&raw.to_string(), TODAY).is_err());
    }
    let mut file = empty();
    apply_reserve(&mut file, &a, TODAY, false, U256::ONE).unwrap();
    let floor = parse_spend_file(&legacy(TODAY, "1", "0"), TODAY).unwrap();
    for mut ledger in [file, floor] {
        let before = ledger.clone();
        assert!(effective_today_totals(&ledger, &b, TODAY - 1).is_err());
        assert!(apply_reserve(&mut ledger, &a, TODAY - 1, true, U256::ONE).is_err());
        assert_eq!(ledger, before);
    }
}

#[test]
fn owner_keys_are_validated_canonical_and_unique() {
    let entry = legacy(TODAY, "3", "0");
    let upper = A.to_ascii_uppercase();
    let raw = |key: &str| format!(r#"{{"v":2,"by_owner":{{"{key}":{entry}}}}}"#);
    for key in ["", "0xab", "0x0000000000000000000000000000000000000000"] {
        assert!(parse_spend_file(&raw(key), TODAY).is_err());
    }
    let file = parse_spend_file(&raw(&upper), TODAY).unwrap();
    assert_eq!(file.by_owner[A].usdc, "3");
    for alias in [A, &upper] {
        let duplicate = format!(r#"{{"v":2,"by_owner":{{"{A}":{entry},"{alias}":{entry}}}}}"#);
        assert!(parse_spend_file(&duplicate, TODAY).is_err());
    }
}

#[test]
fn switching_seeds_preserves_independent_reservations() {
    let (a, b) = owners();
    let mut file = parse_spend_file(&legacy(TODAY, "1", "2"), TODAY).unwrap();
    {
        let reservation = Reservation {
            id: crate::history::new_record_id(),
            owner: a.clone(),
            chain_id: 8453,
            day: TODAY,
            is_usdc: true,
            amount: U256::from(5),
            auto: false,
        };
        apply_reserve(
            &mut file,
            &reservation.owner,
            reservation.day,
            reservation.is_usdc,
            reservation.amount,
        )
        .unwrap();
    }
    totals(&file, &b, TODAY, 1, 2);
    apply_reserve(&mut file, &b, TODAY, false, U256::from(9)).unwrap();
    let saved = serde_json::to_string(&file).unwrap();
    assert!(!saved.contains("refunded"));
    let mut file = parse_spend_file(&saved, TODAY).unwrap();
    totals(&file, &a, TODAY, 6, 2);
    apply_reserve(&mut file, &a, TODAY, false, U256::from(3)).unwrap();
    totals(&file, &a, TODAY, 6, 5);
    totals(&file, &b, TODAY, 1, 11);
}

#[test]
fn refunds_cannot_consume_another_owner_or_legacy_floor() {
    let (a, b) = owners();
    let mut file = parse_spend_file(&legacy(TODAY, "3", "4"), TODAY).unwrap();
    apply_reserve(&mut file, &a, TODAY, true, U256::from(8)).unwrap();
    assert!(!apply_refund_once(&mut file, &b, TODAY, "k", true, U256::ONE, false).unwrap());
    apply_reserve(&mut file, &b, TODAY, false, U256::from(5)).unwrap();
    assert!(!apply_refund_once(&mut file, &a, TODAY - 1, "k", true, U256::ONE, false).unwrap());
    assert!(!apply_refund_once(&mut file, &a, TODAY, "k", true, U256::ZERO, false).unwrap());
    totals(&file, &a, TODAY, 11, 4);
    assert!(!apply_refund_once(&mut file, &a, TODAY, "k", true, U256::MAX, false).unwrap());
    assert!(apply_refund_once(&mut file, &a, TODAY, "k", true, U256::from(8), false).unwrap());
    assert!(!apply_refund_once(&mut file, &a, TODAY, "k", true, U256::ONE, false).unwrap());
    totals(&file, &a, TODAY, 3, 4);
    totals(&file, &b, TODAY, 3, 9);
}

#[test]
fn refund_keys_are_scoped_to_owner_and_day_across_reloads() {
    let (a, b) = owners();
    let mut file = parse_spend_file(&legacy(TODAY, "1", "0"), TODAY).unwrap();
    for owner in [&a, &b] {
        apply_reserve(&mut file, owner, TODAY, false, U256::from(6)).unwrap();
        assert!(!apply_refund_once(&mut file, owner, TODAY - 1, "k", false, U256::ONE, false).unwrap());
        assert!(!apply_refund_once(&mut file, owner, TODAY, "", false, U256::ONE, false).unwrap());
        assert!(apply_refund_once(&mut file, owner, TODAY, "k", false, U256::ONE, false).unwrap());
    }
    let mut file = parse_spend_file(&serde_json::to_string(&file).unwrap(), TODAY).unwrap();
    assert!(!apply_refund_once(&mut file, &a, TODAY, "k", false, U256::ONE, false).unwrap());
    totals(&file, &a, TODAY, 1, 5);
    totals(&file, &b, TODAY, 1, 5);
    let other = file.by_owner[B].clone();
    apply_reserve(&mut file, &a, TODAY + 1, true, U256::from(4)).unwrap();
    assert!(file.legacy_floor.is_none());
    assert!(file.by_owner[A].refunded.is_empty());
    assert!(apply_refund_once(&mut file, &a, TODAY + 1, "k", true, U256::ONE, false).unwrap());
    totals(&file, &a, TODAY + 1, 3, 0);
    totals(&file, &b, TODAY + 1, 0, 0);
    assert_eq!(file.by_owner[B], other);
}

#[test]
fn totals_and_reservations_reject_overflow_without_mutation() {
    let (a, _) = owners();
    for usdc in [true, false] {
        let mut file = empty();
        apply_reserve(&mut file, &a, TODAY, usdc, U256::MAX).unwrap();
        let before = file.clone();
        assert!(apply_reserve(&mut file, &a, TODAY, usdc, U256::ONE).is_err());
        assert_eq!(file, before);
        file.legacy_floor = parse_spend_file(&legacy(TODAY, "1", "1"), TODAY)
            .unwrap()
            .legacy_floor;
        assert!(effective_today_totals(&file, &a, TODAY).is_err());
        let mut file = parse_spend_file(&legacy(TODAY, "1", "1"), TODAY).unwrap();
        assert!(apply_reserve(&mut file, &a, TODAY, usdc, U256::MAX).is_err());
        assert!(file.by_owner.is_empty());
    }
}

#[test]
fn autopay_share_is_tracked_separately_and_refunded_only_for_autopay() {
    let (a, b) = owners();
    let mut file = empty();
    let cap = U256::from(10);
    let auto = |file: &mut SpendFileV2, v: u64| {
        apply_reserve(file, &a, TODAY, true, U256::from(v)).unwrap();
        apply_auto_reserve(file, &a, TODAY, U256::from(v), cap).unwrap()
    };
    // 소액 반복은 전역 하루 한도보다 먼저 자율 하루 한도에서 멈춘다.
    for _ in 0..3 {
        assert!(auto(&mut file, 3));
    }
    let mut over = file.clone();
    assert!(!auto(&mut over, 3));
    assert_eq!(auto_today(&file, &a, TODAY).unwrap(), U256::from(9));
    assert!(!apply_auto_reserve(&mut file.clone(), &a, TODAY, U256::ONE, U256::ZERO).unwrap());
    assert!(apply_auto_reserve(&mut file.clone(), &b, TODAY, U256::ONE, cap).is_err());

    // 수동 결제 환불은 자율 사용액을 깎지 않는다.
    apply_reserve(&mut file, &a, TODAY, true, U256::from(5)).unwrap();
    assert!(apply_refund_once(&mut file, &a, TODAY, "manual", true, U256::from(5), false).unwrap());
    assert_eq!(auto_today(&file, &a, TODAY).unwrap(), U256::from(9));
    // 자율 결제 환불은 둘 다 돌려준다.
    assert!(apply_refund_once(&mut file, &a, TODAY, "auto", true, U256::from(3), true).unwrap());
    assert_eq!(auto_today(&file, &a, TODAY).unwrap(), U256::from(6));
    totals(&file, &a, TODAY, 6, 0);
    // 자율 사용액보다 큰 자율 환불은 아무것도 바꾸지 않는다.
    let before = file.clone();
    assert!(!apply_refund_once(&mut file, &a, TODAY, "x", true, U256::from(7), true).unwrap());
    assert_eq!(file, before);

    let saved = serde_json::to_string(&file).unwrap();
    assert!(saved.contains("\"auto_usdc\":\"6\""));
    assert_eq!(parse_spend_file(&saved, TODAY).unwrap(), file);
    // 다음 날에는 자율 사용액도 새로 시작한다.
    assert_eq!(auto_today(&file, &a, TODAY + 1).unwrap(), U256::ZERO);
}

#[test]
fn ledger_without_autopay_share_stays_byte_compatible() {
    let v08 = format!(r#"{{"v":2,"by_owner":{{"{A}":{{"day":{TODAY},"usdc":"5","eth":"0"}}}}}}"#);
    let file = parse_spend_file(&v08, TODAY).unwrap();
    assert_eq!(file.by_owner[A].auto_usdc, "0");
    assert_eq!(serde_json::to_string(&file).unwrap(), v08);
    for bad in [json!("x"), json!(""), json!("6"), json!(1)] {
        let raw = json!({"v":2,"by_owner":{(A):{"day":TODAY,"usdc":"5","eth":"0","auto_usdc":bad}}});
        assert!(parse_spend_file(&raw.to_string(), TODAY).is_err(), "{bad}");
    }
}

#[test]
fn manual_refund_never_breaks_auto_usdc_invariant() {
    let (a, _) = owners();
    let mut file = empty();
    // 자율 9 + 수동 1 = 총 10
    apply_reserve(&mut file, &a, TODAY, true, U256::from(9)).unwrap();
    assert!(apply_auto_reserve(&mut file, &a, TODAY, U256::from(9), U256::from(10)).unwrap());
    apply_reserve(&mut file, &a, TODAY, true, U256::from(1)).unwrap();

    // 수동 환불 2를 적용하면 usdc(8) < auto_usdc(9)가 되므로 거부하고 상태를 유지해야 한다.
    let before = file.clone();
    assert!(!apply_refund_once(&mut file, &a, TODAY, "m-over", true, U256::from(2), false).unwrap());
    assert_eq!(file, before);

    // 수동 환불 1은 usdc(9) == auto_usdc(9)로 불변식을 지키므로 허용되고 재파싱도 통과한다.
    assert!(apply_refund_once(&mut file, &a, TODAY, "m-exact", true, U256::from(1), false).unwrap());
    totals(&file, &a, TODAY, 9, 0);
    assert_eq!(auto_today(&file, &a, TODAY).unwrap(), U256::from(9));
    let saved = serde_json::to_string(&file).unwrap();
    assert_eq!(parse_spend_file(&saved, TODAY).unwrap(), file);
}
