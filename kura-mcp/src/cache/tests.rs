use super::*;
use crate::fetch::FetchedBody;
use crate::flow::X402Outcome;
use crate::x402::SettlementEvidence;
use kura_shared::{HistoryEntry, SavingEntry, CACHE_DIR};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::Url;
use std::fs;
use std::path::{Path, PathBuf};

const OWNER: &str = "0x1111111111111111111111111111111111111111";
const FROM: &str = "0x2222222222222222222222222222222222222222";
const PAY_TO: &str = "0x209693bc6afc0c5328ba36faf03c514ef312287c";
const NOW: u64 = 1_900_000_000;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("kura-cache-{}", crate::payment::new_id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scope(url: &str) -> Scope {
    Scope {
        chain_id: 84532,
        owner: OWNER.into(),
        from: FROM.into(),
        agent: "keyless:".into(),
        agent_id: String::new(),
        url: cache_url(url).unwrap(),
    }
}

fn record(s: &Scope, body: &str, stored_at: u64, ttl: u64) -> CachedResponse {
    CachedResponse {
        v: CACHE_VERSION,
        chain_id: s.chain_id,
        owner: s.owner.clone(),
        from: s.from.clone(),
        agent: s.agent.clone(),
        url: s.url.clone(),
        stored_at,
        expires_at: stored_at + ttl,
        status: 200,
        content_type: "application/json".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body_b64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, body),
        sha256: super::store::sha256_hex(body.as_bytes()),
        bytes: body.len() as u64,
        amount: "0.01".into(),
        pay_to: PAY_TO.into(),
        origin: "https://seller.example".into(),
    }
}

#[test]
fn ttl_follows_the_sellers_cache_control() {
    let table: &[(&str, Option<u64>)] = &[
        ("max-age=60", Some(60)),
        ("public, MAX-AGE=120", Some(120)),
        ("private, max-age=\"30\"", Some(30)),
        ("max-age=60, max-age=10", Some(10)),
        ("max-age=0", None),
        ("max-age=-5", None),
        ("max-age=abc", None),
        ("max-age=", None),
        ("no-store, max-age=60", None),
        ("max-age=60, No-Cache", None),
        ("no-cache=\"set-cookie\", max-age=60", None),
        ("public", None),
        ("", None),
        ("s-maxage=60", None),
        ("max-age=99999999", Some(99_999_999)),
    ];
    for (raw, want) in table {
        assert_eq!(ttl_from_cache_control(raw), *want, "{raw}");
    }
}

#[test]
fn ttl_joins_lines_subtracts_age_and_caps() {
    let h = |pairs: &[(&'static str, &'static str)]| {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.append(*k, HeaderValue::from_static(v));
        }
        m
    };
    assert_eq!(ttl_from_headers(&h(&[])), None);
    assert_eq!(
        ttl_from_headers(&h(&[
            ("cache-control", "public"),
            ("cache-control", "max-age=90")
        ])),
        Some(90)
    );
    assert_eq!(
        ttl_from_headers(&h(&[
            ("cache-control", "max-age=90"),
            ("cache-control", "no-store")
        ])),
        None
    );
    assert_eq!(
        ttl_from_headers(&h(&[("cache-control", "max-age=90"), ("age", "30")])),
        Some(60)
    );
    assert_eq!(
        ttl_from_headers(&h(&[("cache-control", "max-age=90"), ("age", "90")])),
        None
    );
    assert_eq!(
        ttl_from_headers(&h(&[("cache-control", "max-age=90"), ("age", "x")])),
        None
    );
    assert_eq!(
        ttl_from_headers(&h(&[("cache-control", "max-age=999999")])),
        Some(kura_shared::CACHE_MAX_TTL_SECS)
    );
}

#[test]
fn cache_url_drops_fragment_and_refuses_credentials() {
    assert_eq!(
        cache_url(" https://Seller.Example/a?q=1#top ").as_deref(),
        Some("https://seller.example/a?q=1")
    );
    assert_eq!(cache_url("https://u:p@seller.example/a"), None);
    assert_eq!(cache_url("ftp://seller.example/a"), None);
    assert_eq!(cache_url("not a url"), None);
    assert_eq!(
        display_url("https://u:p@seller.example/a/b?key=secret#f"),
        "https://seller.example/a/b"
    );
}

#[test]
fn every_scope_value_is_its_own_slot() {
    let dir = TempDir::new();
    let base = scope("https://seller.example/data?q=1");
    store_in(&dir.0, &record(&base, "{\"a\":1}", NOW, 60), NOW).unwrap();
    assert!(lookup_in(&dir.0, &base, NOW + 1).is_some());
    let variants = [
        Scope {
            chain_id: 8453,
            ..base.clone()
        },
        Scope {
            owner: "0x3333333333333333333333333333333333333333".into(),
            ..base.clone()
        },
        Scope {
            from: OWNER.into(),
            ..base.clone()
        },
        Scope {
            agent: "0x4444444444444444444444444444444444444444".into(),
            ..base.clone()
        },
        Scope {
            agent: "keyless:codex".into(),
            ..base.clone()
        },
        Scope {
            url: cache_url("https://seller.example/data?q=2").unwrap(),
            ..base.clone()
        },
    ];
    for v in &variants {
        assert_ne!(v.file_name(), base.file_name());
        assert!(lookup_in(&dir.0, v, NOW + 1).is_none(), "{v:?}");
    }
}

#[test]
fn a_file_under_the_wrong_name_is_not_served() {
    let dir = TempDir::new();
    let a = scope("https://seller.example/a");
    let b = scope("https://seller.example/b");
    let bytes = serde_json::to_vec(&record(&b, "{}", NOW, 60)).unwrap();
    fs::write(dir.0.join(a.file_name()), bytes).unwrap();
    assert!(lookup_in(&dir.0, &a, NOW).is_none());
}

#[test]
fn expired_or_damaged_entries_are_removed() {
    let dir = TempDir::new();
    let s = scope("https://seller.example/a");
    let path = dir.0.join(s.file_name());
    store_in(&dir.0, &record(&s, "{}", NOW, 60), NOW).unwrap();
    assert!(lookup_in(&dir.0, &s, NOW + 60).is_none());
    assert!(!path.exists());

    let mut bad = record(&s, "{\"x\":1}", NOW, 60);
    bad.sha256 = "00".repeat(32);
    store_in(&dir.0, &bad, NOW).unwrap();
    assert!(lookup_in(&dir.0, &s, NOW).is_none());
    assert!(!path.exists());

    fs::write(&path, b"not json").unwrap();
    assert!(lookup_in(&dir.0, &s, NOW).is_none());
    assert!(!path.exists());

    let future = record(&s, "{}", NOW + 3600, 60);
    store_in(&dir.0, &future, NOW + 3600).unwrap();
    assert!(lookup_in(&dir.0, &s, NOW).is_none());
}

#[cfg(unix)]
#[test]
fn files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let cache = dir.0.join(CACHE_DIR);
    let s = scope("https://seller.example/a");
    store_in(&cache, &record(&s, "{}", NOW, 60), NOW).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&cache), 0o700);
    assert_eq!(mode(&cache.join(s.file_name())), 0o600);
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn eviction_drops_oldest_first_and_keeps_the_new_entry() {
    let dir = TempDir::new();
    let scopes: Vec<Scope> = (0..5)
        .map(|i| scope(&format!("https://seller.example/{i}")))
        .collect();
    for (i, s) in scopes.iter().enumerate() {
        store_in(&dir.0, &record(s, "{\"v\":1}", NOW + i as u64, 600), NOW).unwrap();
    }
    let keep = scopes[0].file_name();
    evict_in(&dir.0, NOW, 3, u64::MAX, &keep);
    let left = names(&dir.0);
    assert_eq!(left.len(), 3);
    assert!(left.contains(&keep));
    assert!(left.contains(&scopes[4].file_name()));
    assert!(!left.contains(&scopes[1].file_name()));
    assert!(!left.contains(&scopes[2].file_name()));

    let size = fs::metadata(dir.0.join(&keep)).unwrap().len();
    evict_in(&dir.0, NOW, 100, size * 2, &keep);
    let left = names(&dir.0);
    assert_eq!(left.len(), 2);
    assert!(left.contains(&keep) && left.contains(&scopes[4].file_name()));
}

#[test]
fn eviction_cleans_expired_and_unreadable_but_skips_links_and_strangers() {
    let dir = TempDir::new();
    let live = scope("https://seller.example/live");
    let old = scope("https://seller.example/old");
    store_in(&dir.0, &record(&live, "{}", NOW, 600), NOW).unwrap();
    store_in(&dir.0, &record(&old, "{}", NOW - 600, 60), NOW).unwrap();
    let broken = format!("{}.json", "ab".repeat(32));
    fs::write(dir.0.join(&broken), b"{").unwrap();
    fs::write(dir.0.join("notes.txt"), b"keep me").unwrap();
    let outside = TempDir::new();
    let target = outside.0.join("target.json");
    fs::write(&target, b"{").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, dir.0.join(format!("{}.json", "cd".repeat(32)))).unwrap();
    evict_in(&dir.0, NOW, 100, u64::MAX, "");
    let left = names(&dir.0);
    assert!(left.contains(&live.file_name()));
    assert!(!left.contains(&old.file_name()));
    assert!(!left.contains(&broken));
    assert!(left.contains(&"notes.txt".to_string()));
    assert!(target.exists());
    #[cfg(unix)]
    assert!(left.contains(&format!("{}.json", "cd".repeat(32))));
}

#[test]
fn paid_response_meta_is_handed_over_once() {
    let mut h = HeaderMap::new();
    h.insert("cache-control", HeaderValue::from_static("max-age=120"));
    h.insert(
        "content-type",
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert("payment-response", HeaderValue::from_static("eyJ9"));
    h.insert("set-cookie", HeaderValue::from_static("secret=1"));
    let meta = PaidResponse::from_headers(&h);
    assert_eq!(meta.ttl, Some(120));
    assert_eq!(meta.headers.len(), 2);
    assert!(meta.headers.iter().all(|(k, _)| k != "set-cookie"));
    h.insert("content-encoding", HeaderValue::from_static("gzip"));
    assert_eq!(PaidResponse::from_headers(&h).ttl, None);

    note_paid_response(Some("nonce-a"), &h);
    note_paid_response(None, &h);
    assert!(take_paid_response("nonce-a").is_some());
    assert!(take_paid_response("nonce-a").is_none());
}

fn paid(body: &str) -> X402Outcome {
    X402Outcome::Paid {
        notice: String::new(),
        http_status: 200,
        evidence: SettlementEvidence::Verified {
            tx: format!("0x{}", "ab".repeat(32)),
        },
        amount: "0.01".into(),
        pay_to: PAY_TO.into(),
        resource: "https://seller.example/a".into(),
        settlement: "eyJ9".into(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: FetchedBody {
            text: body.into(),
            content_type: "application/json".into(),
            bytes: body.len(),
            ..FetchedBody::default()
        },
    }
}

fn facts<'a>(s: &'a Scope, url: &'a Url) -> PaidFacts<'a> {
    PaidFacts {
        scope: s,
        final_url: url,
        redirected: false,
        chain_id: s.chain_id,
        from: FROM,
        root_owner: Some(OWNER),
        response: Some(PaidResponse {
            ttl: Some(300),
            headers: vec![("content-type".into(), "application/json".into())],
        }),
    }
}

#[test]
fn only_settled_complete_direct_text_responses_are_kept() {
    let dir = TempDir::new();
    let url = Url::parse("https://seller.example/a").unwrap();
    let s = scope(url.as_str());
    let cache = dir.0.join(CACHE_DIR);
    assert!(keep_paid_in(
        &dir.0,
        &facts(&s, &url),
        &paid("{\"ok\":1}"),
        NOW
    ));
    let (rec, body) = lookup_in(&cache, &s, NOW + 299).unwrap();
    assert_eq!(body, b"{\"ok\":1}");
    assert_eq!((rec.expires_at, rec.amount.as_str()), (NOW + 300, "0.01"));
    assert_eq!(rec.origin, "https://seller.example");
    fs::remove_dir_all(&cache).unwrap();

    let other = Url::parse("https://seller.example/b").unwrap();
    let mut refused: Vec<(&str, PaidFacts, X402Outcome)> = vec![
        (
            "redirected",
            PaidFacts {
                redirected: true,
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
        ("other url", facts(&s, &other), paid("{}")),
        (
            "chain",
            PaidFacts {
                chain_id: 8453,
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
        (
            "account",
            PaidFacts {
                from: OWNER,
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
        (
            "owner",
            PaidFacts {
                root_owner: None,
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
        (
            "no meta",
            PaidFacts {
                response: None,
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
        (
            "no ttl",
            PaidFacts {
                response: Some(PaidResponse {
                    ttl: None,
                    headers: vec![],
                }),
                ..facts(&s, &url)
            },
            paid("{}"),
        ),
    ];
    let mutate = |f: &dyn Fn(&mut X402Outcome)| {
        let mut o = paid("{}");
        f(&mut o);
        o
    };
    let cases: Vec<(&str, X402Outcome)> = vec![
        (
            "unverified",
            mutate(&|o| {
                if let X402Outcome::Paid { evidence, .. } = o {
                    *evidence = SettlementEvidence::Unverified
                }
            }),
        ),
        (
            "http",
            mutate(&|o| {
                if let X402Outcome::Paid { http_status, .. } = o {
                    *http_status = 500
                }
            }),
        ),
        (
            "notice",
            mutate(&|o| {
                if let X402Outcome::Paid { notice, .. } = o {
                    *notice = "x".into()
                }
            }),
        ),
        (
            "withheld",
            mutate(&|o| {
                if let X402Outcome::Paid { settlement, .. } = o {
                    settlement.clear()
                }
            }),
        ),
        (
            "incomplete",
            mutate(&|o| {
                if let X402Outcome::Paid { body, .. } = o {
                    body.incomplete = true
                }
            }),
        ),
        (
            "file",
            mutate(&|o| {
                if let X402Outcome::Paid { body, .. } = o {
                    body.saved_file = "/tmp/x".into()
                }
            }),
        ),
        (
            "lossy",
            mutate(&|o| {
                if let X402Outcome::Paid { body, .. } = o {
                    body.bytes += 1
                }
            }),
        ),
        (
            "big",
            paid(&"a".repeat(kura_shared::CACHE_ENTRY_MAX_BYTES + 1)),
        ),
    ];
    for (name, out) in cases {
        refused.push((name, facts(&s, &url), out));
    }
    for (name, f, out) in &refused {
        assert!(!keep_paid_in(&dir.0, f, out, NOW), "{name}");
    }
    assert!(!cache.exists());
}

fn saving(ts: u64) -> SavingEntry {
    SavingEntry {
        ts,
        owner: OWNER.into(),
        from: FROM.into(),
        url: "https://seller.example/a".into(),
        origin: "https://seller.example".into(),
        amount: "0.01".into(),
        pay_to: PAY_TO.into(),
        project: "report".into(),
        agent: "codex".into(),
    }
}

#[test]
fn savings_append_privately_and_trim_to_recent_lines() {
    let dir = TempDir::new();
    let path = dir.0.join(kura_shared::savings_file_name(84532));
    for i in 0..20 {
        append_saving_in(&path, &saving(NOW - 1000 + i), 1 << 20, 100).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    append_saving_in(&path, &saving(NOW), 64, 100).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let kept: Vec<SavingEntry> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(kept, vec![saving(NOW)]);
}

fn history(dir: &Path, entries: &[HistoryEntry]) {
    let name = kura_shared::account_file_name(&kura_shared::chain_file_name(84532, "history"), 0);
    fs::write(dir.join(name), serde_json::to_vec(entries).unwrap()).unwrap();
}

fn sent(origin: &str, ts: u64, status: &str, from: &str) -> HistoryEntry {
    HistoryEntry {
        ts,
        token: "USDC".into(),
        status: status.into(),
        origin: origin.into(),
        from: from.into(),
        ..HistoryEntry::default()
    }
}

#[test]
fn seller_rate_blocks_the_tenth_payment_within_a_minute() {
    let dir = TempDir::new();
    let url = Url::parse("https://Seller.Example:443/data?q=1").unwrap();
    let check = || seller_check_in(&dir.0, 84532, 0, FROM, &url, NOW);
    assert!(check().is_ok());
    let o = "https://seller.example";
    let mut list: Vec<HistoryEntry> = (0..9).map(|i| sent(o, NOW - i, "signed", FROM)).collect();
    list.push(sent(o, NOW - 60, "settled", FROM));
    list.push(sent(o, NOW, "rejected", FROM));
    list.push(sent(o, NOW, "signed", OWNER));
    list.push(sent("https://other.example", NOW, "signed", FROM));
    history(&dir.0, &list);
    assert!(check().is_ok());
    list.push(sent(o, NOW - 59, "settle_failed", FROM));
    history(&dir.0, &list);
    let err = check().unwrap_err();
    assert!(
        err.contains("Nothing was paid") || err.contains("결제하지 않았습니다"),
        "{err}"
    );
    let other = Url::parse("https://other.example/x").unwrap();
    assert!(seller_check_in(&dir.0, 84532, 0, FROM, &other, NOW).is_ok());
    assert!(seller_check_in(&dir.0, 8453, 0, FROM, &url, NOW).is_ok());

    history(&dir.0, &[]);
    let name = kura_shared::account_file_name(&kura_shared::chain_file_name(84532, "history"), 0);
    fs::write(dir.0.join(name), b"{broken").unwrap();
    assert!(check().is_err());
}
