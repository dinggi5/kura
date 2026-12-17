use super::*;
use kura_shared::{taint_store_paths, TAINT_MAX_SCAN_BYTES};
use std::fs;

const A: &str = "https://a.example";
const B: &str = "https://b.example";
const X: &str = "0xAaAaAaAaAaAaAaAaAaAaAaAaAaAaAaAaAaAaAaAa";

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn scanned(source: &str, bytes: &[u8]) -> ResponseTaint {
    let mut item = entry(source.into(), 1000);
    scan(&mut item, bytes);
    item
}

#[test]
fn origins_cover_escaped_nested_and_relative_links_without_credentials() {
    let body =
        br#"{"links":["[https://a.example](https://B.example.:443/pay?next=http://C.example:80/x)",
        {"url":"https:\/\/user:secret@d.example:8443\/path?token=abc",
         "other":"\u0068ttps:\u002f\u002fe.example","v":"\/\/f.example\/a",
         "nested":"https%3A%2F%2Fg.example%2Fx"}]}"#;
    let item = scanned(A, body);
    let mut origins = item.cross_origins;
    origins.sort();
    assert_eq!(
        origins,
        [
            "http://c.example",
            B,
            "https://d.example:8443",
            "https://e.example",
            "https://f.example",
            "https://g.example"
        ]
    );
    assert!(!item.partial);
    let item = scanned(
        "http://site.test",
        b"//[::1]:7000/a //localhost:90/a pay.example john@email.example 10.01",
    );
    assert_eq!(
        item.cross_origins,
        [
            "http://[::1]:7000",
            "https://[::1]:7000",
            "http://localhost:90",
            "https://localhost:90",
            "https://pay.example",
            "http://pay.example"
        ]
    );
    assert!(scanned(A, b"https%253A%252F%252Fdouble.example")
        .cross_origins
        .is_empty());
}

#[test]
fn address_must_be_standalone_complete_and_nonzero() {
    let invalid = format!(
        "_{X} {X}_ a{X} {X}z {X}{} {} 0x{}",
        "a".repeat(24),
        &X[..41],
        "0".repeat(40)
    );
    assert!(scanned(A, invalid.as_bytes()).addresses.is_empty());
    let body = format!("한글{X}! ({})", X.to_lowercase());
    assert_eq!(scanned(A, body.as_bytes()).addresses, [X.to_lowercase()]);
    assert_eq!(
        scanned(A, X.replace("0x", "%30%78").as_bytes()).addresses,
        [X.to_lowercase()]
    );
}

#[test]
fn size_utf8_and_independent_item_limits() {
    let mut bytes = vec![b' '; TAINT_MAX_SCAN_BYTES];
    assert!(!scanned(A, &bytes).partial);
    bytes.push(b' ');
    assert!(scanned(A, &bytes).partial);
    bytes.truncate(TAINT_MAX_SCAN_BYTES - 1);
    bytes.extend_from_slice("가".as_bytes());
    assert!(scanned(A, &bytes).partial);
    assert!(scanned(A, b"\xff").partial);
    let body: String = (1..=64)
        .map(|n| format!("https://{n}.site.example/a 0x{n:040x} "))
        .collect();
    let mut item = scanned(A, body.as_bytes());
    scan(&mut item, body.as_bytes());
    assert!(!item.partial);
    assert_eq!((item.cross_origins.len(), item.addresses.len()), (64, 64));
    for extra in [B, X] {
        let mut overflow = item.clone();
        scan(&mut overflow, extra.as_bytes());
        assert!(overflow.partial);
        assert_eq!(
            (overflow.cross_origins.len(), overflow.addresses.len()),
            (64, 64)
        );
    }
}

#[test]
fn redirect_precedes_origin_then_address_then_partial_then_store() {
    let mut first = scanned(A, B.as_bytes());
    let second = scanned("https://other.example", X.as_bytes());
    let mut partial = entry("https://partial.example".into(), 1001);
    partial.partial = true;
    let entries = [partial, second, first.clone()];
    let check = |list: &[ResponseTaint], hops: &[Url], to| {
        decide(list, true, hops, to).tainted_from.unwrap()
    };
    assert_eq!(
        check(&entries, &[url(A), url(B), url(A)], X),
        format!("redirect:{B}")
    );
    assert_eq!(check(&entries, &[url(B)], X), A);
    assert_eq!(check(&entries, &[], X), "https://other.example");
    assert_eq!(check(&entries, &[], ""), "partial:https://partial.example");
    assert_eq!(check(&[], &[], ""), "partial:store");
    first.from_redirect = true;
    assert_eq!(check(&[first], &[url(B)], ""), format!("redirect:{A}"));
    let own = scanned(A, format!("{A}/pay {X}").as_bytes());
    assert!(decide(std::slice::from_ref(&own), false, &[url(A)], X).is_clear());
    assert_eq!(check(&[own, scanned(B, X.as_bytes())], &[url(A)], X), B);
}

#[test]
fn owner_hash_is_canonical_and_unattributed_is_distinct() {
    let key = store::key(Some(X));
    assert_eq!(key, store::key(Some(&X.to_lowercase())));
    assert_eq!(key.len(), 64);
    assert!(kura_shared::taint_key_ok(&key));
    assert_eq!(store::key(None), TAINT_UNATTRIBUTED_KEY);
    assert_eq!(store::key(Some("junk")), TAINT_UNATTRIBUTED_KEY);
}

#[test]
fn store_survives_concurrency_eviction_corruption_loss_and_write_failures() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    let key = TAINT_UNATTRIBUTED_KEY;
    let (path, lock) = taint_store_paths(&dir, key).unwrap();
    let load = |now| store::update(&dir, key, vec![], now).unwrap();
    assert_eq!(load(1000), Default::default());
    std::thread::scope(|scope| {
        for n in 0..16 {
            let dir = &dir;
            scope.spawn(move || {
                store::update(
                    dir,
                    key,
                    vec![scanned(&format!("https://{n}.example"), X.as_bytes())],
                    1000,
                )
                .unwrap();
            });
        }
    });
    let mut entries = load(1000).entries;
    entries.sort_by_key(|e| e.source_origin.clone());
    entries.dedup();
    assert_eq!(entries.len(), 16);
    let store = store::update(&dir, key, vec![scanned(A, X.as_bytes())], 1000).unwrap();
    assert_eq!(store.entries[0].source_origin, A);
    assert_eq!(store.store_degraded_at, Some(1000));
    assert_eq!(load(1900).entries.len(), 16);
    assert_eq!(load(1901), Default::default());
    fs::write(&path, b"{").unwrap();
    assert_eq!(load(1902).store_degraded_at, Some(1902));
    fs::remove_file(&path).unwrap();
    assert_eq!(load(1903).store_degraded_at, Some(1903));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(store::update(&dir, key, vec![scanned(A, X.as_bytes())], 1904).is_err());
    assert_eq!(
        u64::from_le_bytes(fs::read(&lock).unwrap().try_into().unwrap()),
        1904
    );
    fs::remove_dir(&path).unwrap();
    fs::write(&path, br#"{"v":1,"entries":[]}"#).unwrap();
    assert_eq!(load(1905).store_degraded_at, Some(1904));
    assert_eq!(load(2805), Default::default());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (p, mode) in [
            (path.parent().unwrap(), 0o700),
            (&lock, 0o600),
            (&path, 0o600),
        ] {
            assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, mode);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn separate_processes_merge_without_overwriting_live_entries() {
    const HOME: &str = "KURA_TAINT_TEST_DIR";
    if let Some(path) = std::env::var_os(HOME) {
        let item = scanned(
            &format!("https://p{}.example", std::process::id()),
            X.as_bytes(),
        );
        store::update(
            std::path::Path::new(&path),
            TAINT_UNATTRIBUTED_KEY,
            vec![item],
            1000,
        )
        .unwrap();
        return;
    }
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    let mut children: Vec<_> = (0..4)
        .map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(HOME, &dir)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let store = store::update(&dir, TAINT_UNATTRIBUTED_KEY, vec![], 1000).unwrap();
    assert_eq!(store.entries.len(), 4);
    assert!(store.store_degraded_at.is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clock_skew_and_fault_recovery_are_not_clean() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    let key = TAINT_UNATTRIBUTED_KEY;
    let item = entry(A.into(), 1061);
    let result = store::update(&dir, key, vec![item], 1000).unwrap();
    assert_eq!(result.store_degraded_at, Some(1000));
    assert!(result.entries.is_empty());
    let (_, lock) = taint_store_paths(&dir, key).unwrap();
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    assert!(store::update(&dir, key, vec![], 1100).is_err());
    fs::remove_dir(&lock).unwrap();
    let result = store::update(&dir, key, vec![], 1200).unwrap();
    assert_eq!(result.store_degraded_at, Some(1100));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bare_domains_keep_ports_and_repeated_evidence_refreshes_without_eviction() {
    let item = scanned(
        A,
        b"Pay.Example.:08443/path pay.example:443 pay.example:8443 bad.example:65536 fake.example:80@user.example",
    );
    assert_eq!(
        item.cross_origins,
        ["https://pay.example:8443", "https://pay.example"]
    );
    assert_eq!(
        scanned("http://source.example", b"pay.example:80").cross_origins,
        ["https://pay.example:80", "http://pay.example"]
    );
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    let key = TAINT_UNATTRIBUTED_KEY;
    for now in 1000..1020 {
        let mut item = scanned(A, b"Pay.Example:8443/path");
        item.at_secs = now;
        let file = store::update(&dir, key, vec![item], now).unwrap();
        assert_eq!(file.store_degraded_at, None);
        assert_eq!(file.entries.len(), 1);
        assert_eq!(file.entries[0].at_secs, now);
        assert_eq!(
            decide(
                &file.entries,
                false,
                &[url("https://pay.example:8443/pay")],
                ""
            ),
            TaintEvidence::tainted(A)
        );
        assert!(decide(&file.entries, false, &[url("https://pay.example")], "").is_clear());
    }
    fs::remove_dir_all(dir).unwrap();
}
