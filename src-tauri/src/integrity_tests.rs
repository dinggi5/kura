use super::*;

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
        &encode(&[digest(old_bytes)]),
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
