use super::*;
use codec::{encode_v1, HEAD_V1, HEAD_V2};
use keys::legacy_account_for_path;

fn temp() -> (crate::store::test_dir::Guard, std::path::PathBuf) {
    let guard = crate::store::test_dir::use_temp("integrity");
    let path = guard.0.join("f.json");
    (guard, path)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    commit(
        path,
        bytes,
        || {
            crate::store::write_atomic(&path.to_path_buf(), bytes)
                .map_err(WriteErr::Uncertain)
        },
        |e| e,
    )
}

#[test]
fn first_run_and_legacy_files_are_told_apart_from_missing_ones() {
    let (_g, path) = temp();
    assert_eq!(check(&path, None).unwrap(), Check::Fresh);
    assert_eq!(check(&path, Some(b"old")).unwrap(), Check::Unanchored);
    write(&path, b"a").unwrap();
    assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
    assert_eq!(check(&path, None).unwrap(), Check::Broken);
    assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Broken);
}

#[test]
fn earlier_copies_are_rejected_after_a_new_write() {
    let (_g, path) = temp();
    write(&path, b"a").unwrap();
    write(&path, b"b").unwrap();
    assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Broken);
    assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
}

#[test]
fn an_interrupted_write_accepts_either_content() {
    let (_g, path) = temp();
    write(&path, b"a").unwrap();
    let r: Result<(), String> = commit(
        &path,
        b"b",
        || Err(WriteErr::Uncertain("멈춤".into())),
        |e| e,
    );
    assert!(r.is_err());
    assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
    assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
}

#[test]
fn first_write_not_written_does_not_leave_orphan_checkpoint() {
    let (_g, path) = temp();
    let r: Result<(), String> = commit(
        &path,
        b"a",
        || Err(WriteErr::NotWritten("공간 부족".into())),
        |e| e,
    );
    assert!(r.is_err());
    assert_eq!(check(&path, None).unwrap(), Check::Fresh);
}

#[test]
fn commit_replace_never_includes_preplanted_unanchored_file() {
    let (_g, path) = temp();
    std::fs::write(&path, b"forged").unwrap();
    commit_replace(
        &path,
        b"clean",
        || {
            crate::store::write_atomic(&path.to_path_buf(), b"clean")
                .map_err(WriteErr::NotWritten)
        },
        |e| e,
    )
    .unwrap();
    assert_eq!(check(&path, Some(b"forged")).unwrap(), Check::Broken);
    assert_eq!(check(&path, Some(b"clean")).unwrap(), Check::Verified);
}

#[test]
fn a_tampered_copy_is_not_accepted_alongside_a_new_write() {
    let (_g, path) = temp();
    write(&path, b"a").unwrap();
    std::fs::write(&path, b"x").unwrap();
    let r: Result<(), String> = commit(
        &path,
        b"b",
        || Err(WriteErr::Uncertain("멈춤".into())),
        |e| e,
    );
    assert!(r.is_err());
    assert_eq!(check(&path, Some(b"x")).unwrap(), Check::Broken);
    assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
}

#[test]
fn store_failures_block_reads_and_writes() {
    let (_g, path) = temp();
    crate::secure_store::set_failing(true);
    assert!(check(&path, None).is_err());
    assert!(write(&path, b"a").is_err());
    assert!(!path.exists());
    crate::secure_store::set_failing(false);
}

#[test]
fn a_malformed_head_accepts_nothing() {
    let (_g, path) = temp();
    crate::secure_store::set(&account(&path), b"\x01\x05xx").unwrap();
    assert_eq!(check(&path, Some(b"")).unwrap(), Check::Broken);
}

#[test]
fn folder_switch_between_jigap_and_kura_never_resets_checkpoint() {
    let guard = crate::store::test_dir::use_temp("integrity-switch");
    let legacy = guard.0.join(".jigap/spend-8453.json");
    let kura = guard.0.join(".kura/spend-8453.json");

    // 1) 구버전(v0.8.0)이 ~/.jigap 경로 해시로만 기준점을 써 둔 경우, ~/.kura로 전환해도 Check::Fresh가 되지 않는다.
    let old_bytes = br#"{"spent":"1000000"}"#;
    crate::secure_store::set(
        &legacy_account_for_path(&legacy),
        &encode_v1(&[digest(old_bytes)]),
    )
    .unwrap();
    assert_eq!(check(&legacy, Some(old_bytes)).unwrap(), Check::Verified);
    assert_eq!(check(&kura, None).unwrap(), Check::Broken);
    assert_eq!(check(&kura, Some(b"{}")).unwrap(), Check::Broken);

    // 2) 새 v2 기준점을 ~/.kura에서 쓴 뒤 ~/.jigap으로 역전환해도 동일하게 차단된다.
    let next_bytes = br#"{"spent":"2000000"}"#;
    write(&kura, next_bytes).unwrap();
    clear_cache();
    assert_eq!(check(&legacy, None).unwrap(), Check::Broken);
    assert_eq!(check(&legacy, Some(old_bytes)).unwrap(), Check::Broken);
    assert_eq!(check(&kura, Some(next_bytes)).unwrap(), Check::Verified);

    // 3) forget은 v2와 구버전 기준점을 모두 정리한다.
    forget(&kura).unwrap();
    clear_cache();
    assert_eq!(check(&kura, None).unwrap(), Check::Fresh);
    assert_eq!(check(&legacy, None).unwrap(), Check::Fresh);
}

// 서명된 봉인 기준이 있는 지갑 — 기준점은 K_cp로 인증하고, 기준·키가 사라지거나 바뀌면 모두 막는다.
mod signed {
    use super::*;
    use crate::policy::{chain_file_name, BASE_MAINNET_ID, BASE_SEPOLIA_ID};
    use crate::secure_store::{
        delete_legacy, get_legacy_raw, get_protected_raw, plant_legacy, set_protected_mode,
    };

    struct Wallet {
        _serial: tokio::sync::MutexGuard<'static, ()>,
        guard: crate::store::test_dir::Guard,
        owner: crate::policy::WalletOwner,
    }

    fn sealed(tag: &str) -> Wallet {
        let serial = crate::finance::TEST_GATE.blocking_lock();
        let guard = crate::store::test_dir::use_temp(tag);
        crate::wallet::fixture_wallet();
        Wallet {
            _serial: serial,
            guard,
            owner: crate::wallet::identity::current_root_owner().unwrap(),
        }
    }

    impl Wallet {
        fn file(&self, chain_id: u64, stem: &str) -> std::path::PathBuf {
            self.guard.0.join(chain_file_name(chain_id, stem))
        }

        fn put(&self, path: &Path, bytes: &[u8]) {
            write(path, bytes).unwrap();
        }
    }

    fn restart() {
        clear_cache();
        crate::checkpoint_key::clear_cache();
        crate::seal::anchor_forget_cache_for_test();
    }

    #[test]
    fn signed_heads_reject_overwrites_transplants_and_downgrades() {
        let w = sealed("head-v2-forgery");
        let spend = w.file(BASE_MAINNET_ID, "spend");
        let pins = w.file(BASE_MAINNET_ID, "pins");
        w.put(&spend, b"spend");
        w.put(&pins, b"pins");
        assert_eq!(check(&spend, Some(b"spend")).unwrap(), Check::Verified);
        let head = get_legacy_raw(&account(&spend)).unwrap();
        assert_eq!(head[0], HEAD_V2);

        // 다른 프로세스가 다이제스트만 바꿔 덮어쓴 기준점.
        let mut forged = head.clone();
        forged[2..34].copy_from_slice(&digest(b"forged"));
        plant_legacy(&account(&spend), &forged);
        restart();
        assert_eq!(check(&spend, Some(b"forged")).unwrap(), Check::Broken);
        assert_eq!(check(&spend, Some(b"spend")).unwrap(), Check::Broken);

        // 다른 파일의 유효한 기준점을 옮겨 붙여도 파일명이 MAC에 묶여 있어 통하지 않는다.
        plant_legacy(&account(&spend), &get_legacy_raw(&account(&pins)).unwrap());
        restart();
        assert_eq!(check(&spend, Some(b"pins")).unwrap(), Check::Broken);

        // 서명 없는 v1 형식으로 내려 심어도 받아들이지 않는다.
        plant_legacy(&account(&spend), &encode_v1(&[digest(b"forged")]));
        restart();
        assert_eq!(check(&spend, Some(b"forged")).unwrap(), Check::Broken);
        assert_eq!(check(&pins, Some(b"pins")).unwrap(), Check::Verified);
    }

    #[test]
    fn a_deleted_or_replaced_checkpoint_key_fails_closed() {
        let w = sealed("head-v2-key");
        let spend = w.file(BASE_SEPOLIA_ID, "spend");
        w.put(&spend, b"a");
        let key_account = crate::checkpoint_key::account_for_test(&w.owner);
        let key = get_legacy_raw(&key_account).unwrap();

        delete_legacy(&key_account);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Broken);
        assert_eq!(check(&w.file(BASE_MAINNET_ID, "pins"), None).unwrap(), Check::Broken);
        assert!(write(&spend, b"b").is_err());

        // 공격자가 아는 키로 바꿔 넣으면 커밋먼트와 어긋난다.
        plant_legacy(&key_account, &[7u8; 32]);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Broken);
        assert!(write(&spend, b"b").is_err());

        plant_legacy(&key_account, &key);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);
    }

    #[test]
    fn a_deleted_or_forged_seal_anchor_breaks_sealed_wallet_ledgers() {
        let w = sealed("head-v2-anchor");
        let spend = w.file(BASE_MAINNET_ID, "spend");
        w.put(&spend, b"a");
        let anchor_account = format!("seal-anchor:{}", w.owner);
        let anchor = get_legacy_raw(&anchor_account).unwrap();

        // 장부·기준점까지 함께 지워도 봉인이 필요한 지갑은 최초 실행으로 보지 않는다.
        delete_legacy(&anchor_account);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Broken);
        assert_eq!(check(&w.file(BASE_SEPOLIA_ID, "agent_spend"), None).unwrap(), Check::Broken);
        assert!(write(&spend, b"b").is_err());

        plant_legacy(&anchor_account, b"{\"v\":2}");
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Broken);

        plant_legacy(&anchor_account, &anchor);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);

        crate::secure_store::set_failing(true);
        assert!(check(&spend, Some(b"a")).is_err());
        crate::secure_store::set_failing(false);
        invalidate_failed(&spend);
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);
    }

    #[test]
    fn protected_keychain_ignores_login_keychain_tampering() {
        set_protected_mode(true);
        let w = sealed("head-v2-protected");
        let spend = w.file(BASE_MAINNET_ID, "spend");
        w.put(&spend, b"a");
        assert!(get_protected_raw(&account(&spend)).is_some());
        assert!(get_legacy_raw(&account(&spend)).is_none());

        plant_legacy(&account(&spend), &encode_v1(&[digest(b"x")]));
        plant_legacy(&format!("seal-anchor:{}", w.owner), b"{}");
        plant_legacy(&crate::checkpoint_key::account_for_test(&w.owner), &[7u8; 32]);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);
        assert_eq!(check(&spend, Some(b"x")).unwrap(), Check::Broken);
        delete_legacy(&account(&spend));
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);
        set_protected_mode(false);
    }

    #[test]
    fn login_keychain_heads_move_to_the_protected_keychain() {
        let w = sealed("head-v2-promote");
        let spend = w.file(BASE_MAINNET_ID, "spend");
        w.put(&spend, b"a");
        let anchor_account = format!("seal-anchor:{}", w.owner);
        set_protected_mode(true);
        restart();
        assert_eq!(check(&spend, Some(b"a")).unwrap(), Check::Verified);
        for acct in [
            account(&spend),
            anchor_account,
            crate::checkpoint_key::account_for_test(&w.owner),
        ] {
            assert!(get_protected_raw(&acct).is_some(), "{acct}");
            assert!(get_legacy_raw(&acct).is_none(), "{acct}");
        }
        set_protected_mode(false);
    }

    #[test]
    fn legacy_heads_are_still_written_as_v1_without_a_wallet() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        assert_eq!(get_legacy_raw(&account(&path)).unwrap()[0], HEAD_V1);
    }
}
