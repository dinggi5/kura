use super::*;
use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
use crate::store::test_dir;

const TOKEN_A: &str = "0x1111111111111111111111111111111111111111";
const TOKEN_B: &str = "0x2222222222222222222222222222222222222222";

fn token(addr: &str, symbol: &str) -> Token {
    Token {
        address: addr.into(),
        symbol: symbol.into(),
        decimals: 18,
    }
}

#[test]
fn meta_rejects_lookalikes_and_bad_details() {
    let ok = check_meta(TOKEN_A, " DEGEN\u{202E} ", 18).unwrap();
    assert_eq!(ok.symbol, "DEGEN");
    assert!(check_meta(TOKEN_A, "usdc", 6).is_err());
    assert!(check_meta(TOKEN_A, "Eth", 18).is_err());
    // 보이지 않는 문자 · 모양이 같은 다른 문자 · 전각 · 기호 섞기로 꾸민 이름도 막는다.
    for fake in [
        "US\u{200B}DC",
        "USD\u{0421}",
        "\u{FF35}\u{FF33}\u{FF24}\u{FF23}",
        "USDC.e",
        "u-s-d-c",
        "WETH",
    ] {
        assert!(check_meta(TOKEN_A, fake, 6).is_err(), "{fake}");
    }
    assert_eq!(check_meta(TOKEN_A, "cbBTC", 8).unwrap().symbol, "cbBTC");
    assert_eq!(check_meta(TOKEN_A, "USDbC", 6).unwrap().symbol, "USDbC");
    assert_eq!(check_meta(TOKEN_A, "ETHFI", 18).unwrap().symbol, "ETHFI");
    assert!(check_meta(TOKEN_A, " \n ", 18).is_err());
    assert!(check_meta(TOKEN_A, "BIG", MAX_DECIMALS + 1).is_err());
    assert_eq!(
        clean_symbol(&"A".repeat(40)).chars().count(),
        SYMBOL_MAX_CHARS
    );
}

#[test]
fn parse_drops_bad_rows_usdc_and_duplicates() {
    let usdc = BASE_MAINNET.usdc_address.to_string();
    let raw = format!(
        r#"{{"v":1,"tokens":[
            {{"address":"{}","symbol":"AAA","decimals":18}},
            {{"address":"{TOKEN_A}","symbol":"AAA","decimals":18}},
            {{"address":"not-an-address","symbol":"X","decimals":18}},
            {{"address":"{usdc}","symbol":"FAKE","decimals":6}},
            {{"address":"{TOKEN_B}","symbol":"USDC","decimals":6}}
        ]}}"#,
        TOKEN_A.to_uppercase().replace("0X", "0x")
    );
    let tokens = parse(&raw, BASE_MAINNET).unwrap();
    assert_eq!(tokens, vec![token(TOKEN_A, "AAA")]);
    assert!(parse(r#"{"v":2,"tokens":[]}"#, BASE_MAINNET).is_err());
    assert!(parse(r#"{"v":1,"tokens":[],"extra":1}"#, BASE_MAINNET).is_err());
}

#[test]
fn list_is_per_chain_and_removable() {
    let _dir = test_dir::use_temp("tokens");
    insert(BASE_MAINNET, token(TOKEN_A, "AAA")).unwrap();
    let list = insert(BASE_MAINNET, token(TOKEN_A, "AAA")).unwrap();
    assert_eq!(list.len(), 1);
    assert!(tokens_for(BASE_SEPOLIA).is_empty());
    assert_eq!(tokens_for(BASE_MAINNET), vec![token(TOKEN_A, "AAA")]);
    assert!(normalize_new(BASE_MAINNET, TOKEN_A).is_err());
    assert!(normalize_new(BASE_MAINNET, &BASE_MAINNET.usdc_address.to_string()).is_err());
    assert!(normalize_new(BASE_MAINNET, "0x1234").is_err());
    assert_eq!(normalize_new(BASE_MAINNET, TOKEN_B).unwrap(), TOKEN_B);
    assert!(remove(BASE_MAINNET, TOKEN_A).unwrap().is_empty());
    assert!(tokens_for(BASE_MAINNET).is_empty());
}

#[test]
fn list_is_capped() {
    let _dir = test_dir::use_temp("tokens-cap");
    for i in 0..MAX_TOKENS {
        insert(BASE_SEPOLIA, token(&format!("0x{:040x}", i + 1), "T")).unwrap();
    }
    assert!(insert(BASE_SEPOLIA, token(TOKEN_B.replace('2', "3").as_str(), "T")).is_err());
    assert!(normalize_new(BASE_SEPOLIA, "0x9999999999999999999999999999999999999999").is_err());
}

#[test]
fn broken_file_blocks_save_but_reads_empty() {
    let dir = test_dir::use_temp("tokens-broken");
    let path = dir.0.join(chain_file_name(BASE_MAINNET.chain_id, "tokens"));
    std::fs::write(&path, "{broken").unwrap();
    assert!(tokens_for(BASE_MAINNET).is_empty());
    assert!(insert(BASE_MAINNET, token(TOKEN_A, "AAA")).is_err());
    assert!(remove(BASE_MAINNET, TOKEN_A).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
}

#[test]
fn mainnet_presets_pass_meta_and_expected_chain_guards_mismatches() {
    for (addr, sym, dec) in [
        ("0xfde4c96c8593536e31f229ea8f37b2ada2699bb2", "USDT", 6),
        ("0x60a3e35cc302bfa44cb288bc5a4f316fdb1adb42", "EURC", 6),
        ("0x50c5725949a6f0c72e6c4a641f24049a917db0cb", "DAI", 18),
    ] {
        let tok = check_meta(addr, sym, dec).unwrap();
        assert_eq!((tok.address.as_str(), tok.symbol.as_str(), tok.decimals), (addr, sym, dec));
    }
    assert!(check_expected_chain(BASE_MAINNET, Some(BASE_MAINNET.chain_id)).is_ok());
    assert!(check_expected_chain(BASE_MAINNET, None).is_ok());
    assert!(check_expected_chain(BASE_MAINNET, Some(BASE_SEPOLIA.chain_id)).is_err());
}
