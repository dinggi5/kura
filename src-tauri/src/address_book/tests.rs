use super::*;
use crate::store::test_dir;

const OWNER_A: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OWNER_B: &str = "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PAYEE: &str = "0x1111111111111111111111111111111111111111";

fn owner(raw: &str) -> WalletOwner {
    WalletOwner::parse(raw).unwrap()
}

#[test]
fn clean_name_strips_controls_and_caps() {
    assert_eq!(clean_name("  가게  "), "가게");
    assert_eq!(clean_name("a\u{202E}b\nc"), "abc");
    assert_eq!(clean_name(&"가".repeat(40)).chars().count(), NAME_MAX_CHARS);
    assert_eq!(clean_name(" \u{200F} "), "");
}

#[test]
fn parse_normalizes_and_drops_bad_rows() {
    let raw = format!(
        r#"{{"v":1,"by_owner":{{"{OWNER_A}":{{"0x1111111111111111111111111111111111111111":" 가게\u202e ","not-an-address":"x","0x2222222222222222222222222222222222222222":"  "}}}}}}"#
    );
    let file = parse(&raw).unwrap();
    let names = names_of(&file, &owner(OWNER_A));
    assert_eq!(names.len(), 1);
    assert_eq!(names[PAYEE], "가게");
    assert!(parse(r#"{"v":2,"by_owner":{}}"#).is_err());
    assert!(parse(r#"{"v":1,"by_owner":{},"extra":1}"#).is_err());
}

#[test]
fn names_are_scoped_per_owner_and_removable() {
    let _dir = test_dir::use_temp("address-book");
    let (a, b) = (owner(OWNER_A), owner(OWNER_B));
    let book = set_name_for_owner(&a, &PAYEE.to_uppercase().replace("0X", "0x"), " 가게 ").unwrap();
    assert_eq!(book.names[PAYEE], "가게");
    assert!(book_for_owner(&b).names.is_empty());
    assert_eq!(book_for_owner(&a).names[PAYEE], "가게");
    let book = set_name_for_owner(&a, PAYEE, "   ").unwrap();
    assert!(book.names.is_empty());
    assert!(book_for_owner(&a).names.is_empty());
    assert!(set_name_for_owner(&a, "0x1234", "x").is_err());
}

#[test]
fn broken_file_is_set_aside_on_save() {
    let dir = test_dir::use_temp("address-book-broken");
    let path = dir.0.join("address_book.json");
    std::fs::write(&path, "{broken").unwrap();
    assert!(book_for_owner(&owner(OWNER_A)).names.is_empty());
    let book = set_name_for_owner(&owner(OWNER_A), PAYEE, "가게").unwrap();
    assert_eq!(book.names[PAYEE], "가게");
    let aside: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("address_book.broken-"))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(std::fs::read_to_string(aside[0].path()).unwrap(), "{broken");
}

#[test]
fn names_never_change_trust() {
    let _dir = test_dir::use_temp("address-book-trust");
    let a = owner(OWNER_A);
    set_name_for_owner(&a, PAYEE, "가게").unwrap();
    assert!(!crate::trusted::is_trusted_for_owner(
        crate::chain::active_chain().chain_id,
        &a,
        PAYEE
    ));
}
