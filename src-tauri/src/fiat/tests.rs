// 보조 통화 코드 정규화·시세 응답 해석 단위 테스트.

use super::*;

#[test]
fn normalize_accepts_only_supported_codes() {
    assert_eq!(normalize(None), None);
    assert_eq!(normalize(Some("")), None);
    assert_eq!(normalize(Some("krw")), Some("KRW"));
    assert_eq!(normalize(Some(" USD ")), Some("USD"));
    assert_eq!(normalize(Some("EUR")), None);
    assert_eq!(normalize(Some("BTC")), None);
}

#[test]
fn price_url_is_fixed_and_carries_no_user_data() {
    assert!(PRICE_URL.starts_with("https://"));
    assert!(!PRICE_URL.contains("0x"));
    assert_eq!(PRICE_URL.matches('?').count(), 1);
    assert!(PRICE_URL.ends_with("?currency=USDC"));
}

#[test]
fn parse_rates_keeps_supported_positive_values() {
    let body = br#"{"data":{"currency":"USDC","rates":{
        "USD":"1","KRW":"1338.92","EUR":"0.8881","JPY":"-1","GBP":"x","ETH":"0.0003"}}}"#;
    let r = parse_rates(body).unwrap();
    assert_eq!(r.get("KRW"), Some(&1338.92));
    assert_eq!(r.get("USD"), Some(&1.0));
    assert!(!r.contains_key("EUR"));
    assert!(!r.contains_key("JPY"));
    assert!(!r.contains_key("GBP"));
    assert!(!r.contains_key("ETH"));
}

#[test]
fn parse_rates_rejects_wrong_base_or_shape() {
    assert!(parse_rates(br#"{"data":{"currency":"ETH","rates":{"USD":"3000"}}}"#).is_none());
    assert!(parse_rates(br#"{"data":{"currency":"USDC","rates":{}}}"#).is_none());
    assert!(parse_rates(b"not json").is_none());
}
