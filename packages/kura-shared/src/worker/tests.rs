use super::*;
use crate::BASE_SEPOLIA_ID;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(super) fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kura-worker-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(super) fn rule(id: &str) -> WorkerRule {
    WorkerRule {
        id: id.into(),
        name: " 시세 확인 ".into(),
        enabled: true,
        chain_id: BASE_SEPOLIA_ID,
        trigger: WorkerTrigger::Interval { every_secs: 1_200 },
        target: WorkerTarget::Url {
            url: "https://api.example.com/price?x=1".into(),
            method: WorkerHttpMethod::Get,
            body: None,
        },
        max_price_usdc: "0.010".into(),
        notify: NotifyPolicy::OnChange,
        memo: String::new(),
        created_at: 1,
        updated_at: 2,
    }
}

pub(super) fn run(
    rule_id: &str,
    status: WorkerRunStatus,
    finished_at: u64,
    sha: Option<&str>,
) -> WorkerRunRecord {
    WorkerRunRecord {
        run_id: format!("r-{finished_at}"),
        rule_id: rule_id.into(),
        rule_name: "n".into(),
        chain_id: BASE_SEPOLIA_ID,
        trigger: WorkerRunTrigger::Scheduled,
        started_at: finished_at,
        finished_at,
        status,
        http_status: Some(200),
        paid_usdc: None,
        quoted_usdc: None,
        settlement_tx: None,
        body_sha256: sha.map(str::to_string),
        changed: false,
        should_notify: false,
        summary: String::new(),
        detail: String::new(),
    }
}

#[test]
fn schema_round_trips_and_rejects_unknown_fields() {
    let file = WorkerRulesFile {
        v: 1,
        paused: false,
        rules: vec![rule("price")],
    };
    let json = serde_json::to_value(&file).unwrap();
    assert_eq!(json["rules"][0]["trigger"]["kind"], "interval");
    assert_eq!(json["rules"][0]["target"]["kind"], "url");
    assert_eq!(json["rules"][0]["target"]["method"], "GET");
    assert_eq!(json["rules"][0]["notify"], "on_change");
    assert!(json["rules"][0].get("memo").is_none());
    let back: WorkerRulesFile = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(back, file);

    let mut extra = json.clone();
    extra["rules"][0]["surprise"] = 1.into();
    assert!(serde_json::from_value::<WorkerRulesFile>(extra).is_err());
    let mut extra_target = json.clone();
    extra_target["rules"][0]["target"]["headers"] = serde_json::json!({});
    assert!(serde_json::from_value::<WorkerRulesFile>(extra_target).is_err());
    let mut extra_top = json;
    extra_top["owner"] = "x".into();
    assert!(serde_json::from_value::<WorkerRulesFile>(extra_top).is_err());

    let manual: WorkerTrigger = serde_json::from_str(r#"{"kind":"manual"}"#).unwrap();
    assert_eq!(manual, WorkerTrigger::Manual);
    let svc: WorkerTarget =
        serde_json::from_str(r#"{"kind":"service","service_id":"custom-a"}"#).unwrap();
    assert!(matches!(
        svc,
        WorkerTarget::Service {
            method: None,
            body: None,
            ..
        }
    ));
}

#[test]
fn rule_validation_normalizes_and_rejects() {
    let clean = validate_worker_rule(&rule("price")).unwrap();
    assert_eq!(clean.name, "시세 확인");
    assert_eq!(clean.max_price_usdc, "0.01");
    assert!(validate_worker_rule(&rule("-bad")).is_err());
    assert!(validate_worker_rule(&rule("a--b")).is_err());
    assert!(validate_worker_rule(&rule("Upper")).is_err());
    assert!(validate_worker_rule(&rule(&"a".repeat(49))).is_err());
    assert!(rule_id_ok(&"a".repeat(48)));
    assert!(service_id_ok(&"a".repeat(64)) && !service_id_ok(&"a".repeat(65)));

    let mut r = rule("x");
    r.trigger = WorkerTrigger::Interval { every_secs: 299 };
    assert!(validate_worker_rule(&r).is_err());
    // 이미 저장된 짧은 주기는 거부하지 않고 최소 주기로 올려 읽는다.
    r.trigger = WorkerTrigger::Interval { every_secs: 300 };
    assert_eq!(
        validate_worker_rule(&r).unwrap().trigger,
        WorkerTrigger::Interval { every_secs: MIN_INTERVAL_SECS }
    );
    r.trigger = WorkerTrigger::Interval {
        every_secs: MAX_INTERVAL_SECS + 1,
    };
    assert!(validate_worker_rule(&r).is_err());
    r.trigger = WorkerTrigger::Manual;
    assert!(validate_worker_rule(&r).is_ok());

    let mut r = rule("x");
    r.chain_id = 1;
    assert!(validate_worker_rule(&r).is_err());
    let mut r = rule("x");
    r.name = "a\u{202E}b".into();
    assert!(validate_worker_rule(&r).is_err());
    r.name = "   ".into();
    assert!(validate_worker_rule(&r).is_err());
    let mut r = rule("x");
    r.memo = "m\n".into();
    assert!(
        validate_worker_rule(&r).is_ok(),
        "trim removes trailing newline"
    );
    r.memo = "a\nb".into();
    assert!(validate_worker_rule(&r).is_err());
    r.memo = "가".repeat(121);
    assert!(validate_worker_rule(&r).is_err());
}

#[test]
fn url_target_requires_public_https() {
    for bad in [
        "http://api.example.com/x",
        "https://localhost/x",
        "https://127.0.0.1/x",
        "https://10.0.0.1/x",
        "https://192.168.1.2/x",
        "https://[::1]/x",
        "https://user:pw@api.example.com/x",
        "https://api.example.com/x#frag",
    ] {
        let mut r = rule("x");
        r.target = WorkerTarget::Url {
            url: bad.into(),
            method: WorkerHttpMethod::Get,
            body: None,
        };
        assert!(validate_worker_rule(&r).is_err(), "{bad}");
    }
}

#[test]
fn body_rules_by_method() {
    let obj = Some(serde_json::json!({"q": "x"}));
    let mut r = rule("x");
    r.target = WorkerTarget::Url {
        url: "https://api.example.com/x".into(),
        method: WorkerHttpMethod::Get,
        body: obj.clone(),
    };
    assert!(validate_worker_rule(&r).is_err(), "GET with body");
    r.target = WorkerTarget::Url {
        url: "https://api.example.com/x".into(),
        method: WorkerHttpMethod::Post,
        body: Some(serde_json::json!([1])),
    };
    assert!(validate_worker_rule(&r).is_err(), "non-object body");
    r.target = WorkerTarget::Url {
        url: "https://api.example.com/x".into(),
        method: WorkerHttpMethod::Post,
        body: Some(serde_json::json!({"s": "a".repeat(MAX_STATIC_BODY_BYTES)})),
    };
    assert!(validate_worker_rule(&r).is_err(), "oversized body");
    r.target = WorkerTarget::Url {
        url: "https://api.example.com/x".into(),
        method: WorkerHttpMethod::Post,
        body: obj.clone(),
    };
    assert!(validate_worker_rule(&r).is_ok());

    for method in [None, Some(WorkerHttpMethod::Get)] {
        r.target = WorkerTarget::Service {
            service_id: "custom-a".into(),
            method,
            body: obj.clone(),
        };
        assert!(validate_worker_rule(&r).is_err());
    }
    r.target = WorkerTarget::Service {
        service_id: "custom-a".into(),
        method: Some(WorkerHttpMethod::Post),
        body: obj,
    };
    assert!(validate_worker_rule(&r).is_ok());
    r.target = WorkerTarget::Service {
        service_id: "Bad_ID".into(),
        method: None,
        body: None,
    };
    assert!(validate_worker_rule(&r).is_err());
}

#[test]
fn usdc_amount_boundaries() {
    for bad in [
        "0",
        "-1",
        "0.0000001",
        "00.1",
        "1e-2",
        "",
        " 1",
        "1 ",
        "+1",
        "1.",
        ".5",
        "1234567",
        "0.000000",
    ] {
        assert!(parse_usdc_micro_units(bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        parse_usdc_micro_units("0.01").unwrap(),
        (10_000, "0.01".into())
    );
    assert_eq!(
        parse_usdc_micro_units("1.234567").unwrap(),
        (1_234_567, "1.234567".into())
    );
    assert_eq!(
        parse_usdc_micro_units("2.500").unwrap(),
        (2_500_000, "2.5".into())
    );
    assert_eq!(parse_usdc_micro_units("999999").unwrap().0, 999_999_000_000);
    assert_eq!(parse_usdc_micro_units("0.000001").unwrap().0, 1);
}

#[test]
fn rules_file_limits_and_duplicates() {
    let many = WorkerRulesFile {
        v: 1,
        paused: false,
        rules: (0..=MAX_WORKER_RULES)
            .map(|i| rule(&format!("r{i}")))
            .collect(),
    };
    assert!(validate_worker_rules_file(many).is_err());
    let dup = WorkerRulesFile {
        v: 1,
        paused: false,
        rules: vec![rule("a"), rule("a")],
    };
    assert!(validate_worker_rules_file(dup).is_err());
    let wrong_v = WorkerRulesFile {
        v: 2,
        ..WorkerRulesFile::default()
    };
    assert!(validate_worker_rules_file(wrong_v).is_err());
}

#[test]
fn rules_storage_fails_closed() {
    let dir = temp_dir("rules");
    assert_eq!(
        read_worker_rules_in(&dir).unwrap(),
        WorkerRulesFile::default()
    );
    let file = WorkerRulesFile {
        v: 1,
        paused: true,
        rules: vec![rule("price")],
    };
    write_worker_rules_in(&dir, &file).unwrap();
    let back = read_worker_rules_in(&dir).unwrap();
    assert!(back.paused);
    assert_eq!(back.rules[0].name, "시세 확인");

    let path = worker_rules_path(&dir);
    std::fs::write(&path, b"{not json").unwrap();
    assert!(read_worker_rules_in(&dir).is_err());
    std::fs::write(&path, br#"{"v":1,"rules":[],"extra":1}"#).unwrap();
    assert!(read_worker_rules_in(&dir).is_err());
    std::fs::write(&path, vec![b' '; WORKER_RULES_MAX_BYTES + 1]).unwrap();
    assert!(read_worker_rules_in(&dir).is_err());

    let mut bad = file.clone();
    bad.rules[0].max_price_usdc = "0".into();
    assert!(write_worker_rules_in(&dir, &bad).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn storage_rejects_symlinks() {
    let dir = temp_dir("link");
    let real = dir.join("real.json");
    std::fs::write(&real, br#"{"v":1,"rules":[]}"#).unwrap();
    std::os::unix::fs::symlink(&real, worker_rules_path(&dir)).unwrap();
    assert!(read_worker_rules_in(&dir).is_err());
    assert!(write_worker_rules_in(&dir, &WorkerRulesFile::default()).is_err());
    assert!(std::fs::symlink_metadata(worker_rules_path(&dir))
        .unwrap()
        .file_type()
        .is_symlink());

    let lock_target = dir.join("lock_target");
    std::fs::write(&lock_target, b"").unwrap();
    std::os::unix::fs::symlink(&lock_target, dir.join("worker_daemon.lock")).unwrap();
    assert!(open_lock_nofollow(&dir, "worker_daemon.lock").is_err());

    let runs_real = dir.join("runs_real.json");
    std::fs::write(&runs_real, br#"{"v":1,"runs":[]}"#).unwrap();
    std::os::unix::fs::symlink(&runs_real, worker_runs_path(&dir)).unwrap();
    assert!(read_worker_runs_in(&dir).is_err());
    assert!(append_worker_run_in(&dir, run("a", WorkerRunStatus::Ok, 1, None)).is_err());
    assert!(std::fs::symlink_metadata(worker_runs_path(&dir))
        .unwrap()
        .file_type()
        .is_symlink());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn runs_ring_buffer_trims_and_quarantines() {
    let dir = temp_dir("runs");
    assert!(read_worker_runs_in(&dir).unwrap().runs.is_empty());
    append_worker_run_in(&dir, run("weekly", WorkerRunStatus::Ok, 1, None)).unwrap();
    for i in 0..(WORKER_RUNS_MAX_ENTRIES as u64 + 5) {
        append_worker_run_in(&dir, run("a", WorkerRunStatus::Ok, i + 2, None)).unwrap();
    }
    let runs = read_worker_runs_in(&dir).unwrap();
    assert_eq!(runs.runs.len(), WORKER_RUNS_MAX_ENTRIES);
    assert_eq!(runs.runs[0].finished_at, WORKER_RUNS_MAX_ENTRIES as u64 + 6);
    assert_eq!(runs.runs.last().unwrap().finished_at, 7);
    // 링 버퍼에서 밀려난 긴 주기 규칙의 마지막 완료 시각도 보존된다.
    assert_eq!(runs.last_finished_by_rule().get("weekly"), Some(&1));

    let mut dirty = run("a", WorkerRunStatus::Error, 999, None);
    dirty.detail = format!("x\u{202E}y{}", "z".repeat(MAX_ERROR_CHARS));
    dirty.run_id = "r".repeat(200);
    let saved = append_worker_run_with_notify_in(&dir, Some(NotifyPolicy::OnChange), dirty).unwrap();
    assert!(!saved.runs[0].detail.contains('\u{202E}'));
    assert_eq!(saved.runs[0].detail.chars().count(), MAX_ERROR_CHARS);
    assert_eq!(saved.runs[0].run_id.chars().count(), 64);
    assert!(saved.runs[0].should_notify);

    std::fs::write(worker_runs_path(&dir), b"garbage").unwrap();
    assert!(read_worker_runs_in(&dir).is_err());
    let fresh = append_worker_run_in(&dir, run("b", WorkerRunStatus::Ok, 7, None)).unwrap();
    assert_eq!(fresh.runs.len(), 1);
    let broken = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("worker_runs.json.broken.")
        })
        .count();
    assert_eq!(broken, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn previous_lookup_is_newest_first() {
    let file = WorkerRunsFile {
        v: 1,
        runs: vec![
            run("a", WorkerRunStatus::Error, 30, None),
            run("b", WorkerRunStatus::Ok, 25, Some("bb")),
            run("a", WorkerRunStatus::Ok, 20, Some("new")),
            run("a", WorkerRunStatus::Ok, 10, Some("old")),
        ],
        ..Default::default()
    };
    assert_eq!(
        file.previous_for("a"),
        (Some(WorkerRunStatus::Error), Some("new"))
    );
    assert_eq!(file.previous_for("z"), (None, None));
    assert_eq!(file.last_finished_by_rule().get("a"), Some(&30));
}

#[test]
fn notify_policies() {
    use WorkerRunStatus::*;
    let eval = evaluate_change_and_notify;
    assert_eq!(
        eval(NotifyPolicy::OnChange, Ok, Some("h"), Some("h"), Some(Ok)),
        (false, false)
    );
    assert_eq!(
        eval(NotifyPolicy::OnChange, Ok, Some("h2"), Some("h"), Some(Ok)),
        (true, true)
    );
    assert_eq!(
        eval(NotifyPolicy::OnChange, Error, None, Some("h"), Some(Ok)),
        (false, true)
    );
    assert_eq!(
        eval(NotifyPolicy::OnChange, Ok, Some("h"), None, None),
        (true, true)
    );
    assert_eq!(
        eval(NotifyPolicy::OnChange, Ok, None, Some("h"), Some(Ok)),
        (false, false)
    );
    assert_eq!(
        eval(NotifyPolicy::Always, Ok, Some("h"), Some("h"), Some(Ok)),
        (false, true)
    );
    for s in [Blocked, Uncertain, Error, PausedLocked] {
        assert!(eval(NotifyPolicy::ErrorOnly, s, None, None, Some(s)).1);
    }
    for s in [Ok, SkippedPrice] {
        assert!(!eval(NotifyPolicy::ErrorOnly, s, Some("x"), None, None).1);
    }
}

#[test]
fn jitter_stays_within_ten_percent() {
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..2000u64 {
        let v = jittered_interval_secs(300, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        assert!((270..=330).contains(&v), "{v}");
        seen.insert(v);
    }
    assert!(seen.contains(&270) || seen.len() > 30);
    assert_eq!(jittered_interval_secs(300, 0), 270);
    assert_eq!(jittered_interval_secs(300, 60), 330);
    assert_eq!(jittered_interval_secs(5, 99), 5);
    assert_eq!(jittered_interval_secs(0, 1), 1);
    let v = jittered_interval_secs(3600, u64::MAX);
    assert!((3240..=3960).contains(&v));
}

#[test]
fn sleep_wake_coalesces_to_single_run() {
    let mut r = rule("hourly");
    r.trigger = WorkerTrigger::Interval { every_secs: 3600 };
    let now = 1_000_000u64;
    let last = BTreeMap::from([("hourly".to_string(), now - 10 * 3600)]);
    let mut schedules = BTreeMap::new();
    sync_schedules(
        &mut schedules,
        &[r.clone()],
        &last,
        now,
        BASE_SEPOLIA_ID,
        |_| 7,
    );
    assert_eq!(next_due_rule(&schedules, now).as_deref(), Some("hourly"));

    let finished = now + 2;
    let next = next_due_after_run(finished, 3600, 7);
    schedules.get_mut("hourly").unwrap().next_due_at = next;
    assert!(next >= finished + 3240);
    assert_eq!(
        next_due_rule(&schedules, finished),
        None,
        "밀린 10회를 다시 몰아 실행하지 않는다"
    );
    assert_eq!(next_wakeup_secs(&schedules, finished, 5), 5);
    assert_eq!(next_wakeup_secs(&schedules, next - 2, 5), 2);
    assert_eq!(next_wakeup_secs(&schedules, next + 10, 5), 1);
    assert_eq!(next_wakeup_secs(&BTreeMap::new(), now, 5), 5);
}

#[test]
fn sync_filters_rules_and_orders_due() {
    let now = 50_000u64;
    let mut a = rule("a");
    a.trigger = WorkerTrigger::Interval { every_secs: 1_200 };
    let mut b = rule("b");
    b.enabled = false;
    let mut c = rule("c");
    c.trigger = WorkerTrigger::Manual;
    let mut d = rule("d");
    d.chain_id = crate::BASE_MAINNET_ID;
    let e = rule("e");
    let last = BTreeMap::from([("e".to_string(), now - 100)]);
    let mut schedules = BTreeMap::new();
    schedules.insert(
        "gone".to_string(),
        RuleSchedule {
            next_due_at: 0,
            every_secs: 1_200,
        },
    );
    sync_schedules(
        &mut schedules,
        &[a, b, c, d, e.clone()],
        &last,
        now,
        BASE_SEPOLIA_ID,
        |_| 0,
    );
    assert_eq!(
        schedules.keys().cloned().collect::<Vec<_>>(),
        vec!["a", "e"]
    );
    assert_eq!(schedules["a"].next_due_at, now);
    assert_eq!(schedules["e"].next_due_at, now - 100 + 1_080);
    assert_eq!(next_due_rule(&schedules, now).as_deref(), Some("a"));

    // 주기가 같으면 기존 예정을 보존하고, 바뀌면 다시 잡는다.
    schedules.get_mut("a").unwrap().next_due_at = now + 999;
    let mut a2 = rule("a");
    a2.trigger = WorkerTrigger::Interval { every_secs: 1_200 };
    sync_schedules(
        &mut schedules,
        &[a2.clone(), e.clone()],
        &last,
        now,
        BASE_SEPOLIA_ID,
        |_| 0,
    );
    assert_eq!(schedules["a"].next_due_at, now + 999);
    a2.trigger = WorkerTrigger::Interval { every_secs: 900 };
    sync_schedules(&mut schedules, &[a2, e], &last, now, BASE_SEPOLIA_ID, |_| 0);
    assert_eq!(
        schedules["a"],
        RuleSchedule {
            next_due_at: now,
            every_secs: 900
        }
    );

    let tie = BTreeMap::from([
        (
            "y".to_string(),
            RuleSchedule {
                next_due_at: 5,
                every_secs: 300,
            },
        ),
        (
            "x".to_string(),
            RuleSchedule {
                next_due_at: 5,
                every_secs: 300,
            },
        ),
        (
            "w".to_string(),
            RuleSchedule {
                next_due_at: 9,
                every_secs: 300,
            },
        ),
    ]);
    assert_eq!(next_due_rule(&tie, 10).as_deref(), Some("x"));
    assert_eq!(next_due_rule(&tie, 4), None);
}

#[test]
fn initial_due_handles_clock_skew() {
    assert_eq!(initial_due_at(1000, None, 600, 0), 1000);
    assert_eq!(initial_due_at(1000, Some(400), 600, 0), 1000);
    assert_eq!(initial_due_at(1000, Some(900), 600, 0), 900 + 540);
    assert_eq!(initial_due_at(1000, Some(1_000_000), 600, 0), 1000 + 540);
}
