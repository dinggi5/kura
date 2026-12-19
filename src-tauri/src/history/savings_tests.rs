use super::*;

const OWNER: &str = "0x1111111111111111111111111111111111111111";
const NOW: u64 = 20_000 * 86_400 + 3_600;

fn saving(ts: u64, owner: &str, amount: &str) -> SavingEntry {
    SavingEntry {
        ts,
        owner: owner.into(),
        from: owner.into(),
        url: "https://data.example/tide".into(),
        origin: "https://data.example".into(),
        amount: amount.into(),
        pay_to: String::new(),
        project: String::new(),
        agent: String::new(),
    }
}

#[test]
fn summary_counts_only_this_owner_within_seven_days() {
    let other = "0x9999999999999999999999999999999999999999";
    let entries = vec![
        saving(NOW - 10, OWNER, "0.01"),
        saving(
            NOW - 3_000,
            &OWNER.to_uppercase().replace("0X", "0x"),
            "0.02",
        ),
        saving(NOW - 86_400, OWNER, "0.5"),
        saving(NOW - SAVINGS_KEEP_SECS, OWNER, "9"),
        saving(NOW + 10, OWNER, "9"),
        saving(NOW - 5, other, "9"),
        saving(NOW - 5, OWNER, "not-a-number"),
    ];
    let s = summarize(entries, OWNER, NOW, 6);
    assert_eq!(
        (s.today.as_str(), s.total.as_str(), s.count),
        ("0.03", "0.53", 3)
    );
    assert_eq!(s.recent.first().unwrap().ts, NOW - 10, "새것 먼저");
}

#[test]
fn recent_is_capped() {
    let entries = (0..30).map(|i| saving(NOW - i, OWNER, "0.001")).collect();
    let s = summarize(entries, OWNER, NOW, 6);
    assert_eq!(
        (s.count, s.recent.len(), s.total.as_str()),
        (30, RECENT_MAX, "0.03")
    );
}

#[test]
fn tail_read_skips_the_cut_line() {
    let dir = crate::store::test_dir::use_temp("savings-tail");
    let path = dir.0.join("savings.jsonl");
    let line = |ts| serde_json::to_string(&saving(ts, OWNER, "0.01")).unwrap();
    let body = format!("{}\nbroken\n{}\n{}\n", line(1), line(2), line(3));
    std::fs::write(&path, &body).unwrap();
    assert_eq!(read_tail(&path, 1 << 20).len(), 3, "깨진 줄은 건너뛴다");
    let last = line(3).len() as u64 + 1;
    let got = read_tail(&path, last + 5);
    assert_eq!(got.iter().map(|e| e.ts).collect::<Vec<_>>(), [3]);
    assert!(read_tail(&dir.0.join("missing.jsonl"), 100).is_empty());
}
