// 거래 내역 보관·중복 결제 감지·온체인 확인·x402 정산 반영 단위 테스트.

use super::archive::{archive_tail, archive_tail_checked};
use super::repeat::{
    archive_covers_window, last_same_payment, needs_human_for_repeat_at, recent_in_memory,
    set_aside_recently,
};
use super::settle::{
    apply_settlement, apply_settlements_in, claim_settlements, confirm_at, settle_in_archive,
    Settlement,
};
use super::*;

// 정산 파일 rename 가져오기 시 연속 쓰기 보존과 읽기 불가 묶음 유지를 검증한다.
#[test]
fn settlements_are_claimed_without_loss() {
    let dir = std::env::temp_dir().join(format!("kura-settle-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("x402_settlements.json");
    let one = |n: &str| format!(r#"[{{"nonce":"{n}","tx":"0x1","success":true}}]"#);

    fs::write(&path, one("A")).unwrap();
    let (s1, c1) = claim_settlements(&path);
    assert_eq!(s1.len(), 1);
    fs::write(&path, one("B")).unwrap();
    let (s2, _) = claim_settlements(&path);
    let nonces: Vec<_> = s2.iter().map(|s| s.nonce.as_str()).collect();
    assert!(nonces.contains(&"A") && nonces.contains(&"B"), "{nonces:?}");
    for p in c1 {
        let _ = fs::remove_file(p);
    }
    // 읽기 불가 항목은 소비 목록에 넣지 않아 삭제되지 않는다.
    let stuck = dir.join(".x402_settlements.json.claimed.0.stuck");
    fs::create_dir_all(&stuck).unwrap();
    let (_, c3) = claim_settlements(&path);
    assert!(!c3.contains(&stuck));
    let _ = fs::remove_dir_all(&dir);
}

fn entry(tag: &str) -> HistoryEntry {
    HistoryEntry {
        ts: 0,
        token: "USDC".into(),
        to: "0x0".into(),
        amount: "1".into(),
        status: "sent".into(),
        detail: tag.into(),
        settle_tx: String::new(),
        ..Default::default()
    }
}

fn temp_hot(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kura-hist-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir.join("history-8453.json")
}

fn tags(list: &[HistoryEntry]) -> Vec<String> {
    list.iter().map(|e| e.detail.clone()).collect()
}

// durable 기록의 두 오류(NotWritten / InPlace)가 본 파일 반영 여부를 정확히 구분한다.
#[test]
fn durable_record_failures_say_where_the_row_is() {
    use crate::store::fault::{next, Fail};
    let hot = temp_hot("durable");
    record_at(&hot, entry("old"), 10).unwrap();
    next(Fail::NotWritten);
    assert!(matches!(record_at_with(&hot, entry("a"), 10, true), Err(RecordError::NotWritten(_))));
    assert_eq!(tags(&read_history_at(&hot)), ["old"]);
    next(Fail::NotDurable);
    assert!(matches!(record_at_with(&hot, entry("b"), 10, true), Err(RecordError::InPlace(_))));
    assert_eq!(tags(&read_history_at(&hot)), ["b", "old"]);
    // 일반 쓰기는 durable 오류 주입을 소비하지 않는다.
    next(Fail::NotWritten);
    record_at(&hot, entry("c"), 10).unwrap();
    assert!(record_at_with(&hot, entry("d"), 10, true).is_err());
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// forget_recent 가 지정한 id 의 메모리 사본만 제거한다.
#[test]
fn forget_recent_drops_only_that_id() {
    let mut a = entry("a");
    a.id = "kura80-forget-a".into();
    a.ts = now_secs();
    let mut b = a.clone();
    b.id = "kura80-forget-b".into();
    remember_recent(&a);
    remember_recent(&b);
    forget_recent(&a.id);
    let ids: Vec<_> = recent_in_memory().into_iter().map(|e| e.id).collect();
    assert!(!ids.contains(&a.id) && ids.contains(&b.id), "{ids:?}");
    forget_recent(&b.id);
}

// 선기록한 "unknown" 줄은 본 파일·보관 파일 모두에서 한 번만 최종 상태로 갱신된다.
#[test]
fn pending_entry_is_finished_only_while_unknown() {
    let hot = temp_hot("pending");
    let mut p = entry("0xhash");
    p.status = "unknown".into();
    p.id = "j1".into();
    record_at(&hot, p, 10).unwrap();
    assert!(finish_at(&hot, "j1", "sent", "0xhash").unwrap());
    let list = read_history_at(&hot);
    assert_eq!((list.len(), list[0].status.as_str()), (1, "sent"));
    assert!(!finish_at(&hot, "j1", "failed", "x").unwrap());
    assert_eq!(read_history_at(&hot)[0].status, "sent");
    assert!(!finish_at(&hot, "nope", "sent", "h").unwrap());
    // 보관 파일로 밀려난 "unknown" 항목도 동일하게 갱신된다.
    let mut q = entry("0xq");
    q.status = "unknown".into();
    q.id = "j2".into();
    record_at(&hot, q, 1).unwrap();
    record_at(&hot, entry("newer"), 1).unwrap();
    assert!(finish_at(&hot, "j2", "failed", "x").unwrap());
    let archive = crate::policy::history_archive_path(&hot);
    let arch = crate::policy::read_history_archive(&archive);
    let j2: Vec<_> = arch.iter().filter(|e| e.id == "j2").collect();
    assert_eq!((j2.len(), j2[0].status.as_str(), j2[0].detail.as_str()), (1, "failed", "x"));
    assert_eq!(tags(&read_history_at(&hot)), ["newer"]);
    assert!(!finish_at(&hot, "j2", "sent", "y").unwrap());
    assert!(pending_settled_elsewhere(&hot, "j2"));
    assert!(!pending_settled_elsewhere(&hot, "never"));
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 상한을 초과한 기록은 보관 파일로 이동해 손실 없이 최신순으로 이어 읽힌다.
#[test]
fn overflow_moves_to_archive_without_loss() {
    let hot = temp_hot("overflow");
    for i in 0..7 {
        record_at(&hot, entry(&i.to_string()), 3).unwrap();
    }
    assert_eq!(tags(&read_history_at(&hot)), ["6", "5", "4"]);
    let raw = fs::read_to_string(crate::policy::history_archive_path(&hot)).unwrap();
    assert_eq!(raw.lines().count(), 4, "{raw}");
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 100, "")),
        ["6", "5", "4", "3", "2", "1", "0"]
    );
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 2, "")),
        ["6", "5"]
    );
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 5, "")),
        ["6", "5", "4", "3", "2"]
    );
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 보관 덧붙이기 후 본 파일 저장 전 크래시나 반쪽 줄 뒤에서도 중복·파손 없이 이어 쓴다.
#[test]
fn crash_between_append_and_write_does_not_duplicate() {
    let hot = temp_hot("crash");
    for i in 0..4 {
        record_at(&hot, entry(&i.to_string()), 3).unwrap();
    }
    let archive = crate::policy::history_archive_path(&hot);
    let mut raw = fs::read_to_string(&archive).unwrap();
    raw.push_str(&serde_json::to_string(&entry("1")).unwrap());
    raw.push('\n');
    fs::write(&archive, &raw).unwrap();
    record_at(&hot, entry("4"), 3).unwrap();
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 100, "")),
        ["4", "3", "2", "1", "0"]
    );
    // 개행 없이 끝난 반쪽 줄 뒤에 덧붙여도 새 줄이 정상 파싱된다.
    let mut raw = fs::read_to_string(&archive).unwrap();
    raw.push_str(r#"{"ts":0,"tok"#);
    fs::write(&archive, &raw).unwrap();
    record_at(&hot, entry("5"), 3).unwrap();
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 100, "")),
        ["5", "4", "3", "2", "1", "0"]
    );
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 다건 이동 중 크래시와 256KB 끝 읽기 UTF-8 경계 절단 상황에서도 중복 없이 이어 쓴다.
#[test]
fn multi_evict_crash_does_not_duplicate() {
    // 1~3바이트 패딩으로 3바이트 UTF-8 문자 경계 절단 위상을 모두 덮는다.
    for pad in ["x", "xx", "xxx"] {
        let hot = temp_hot(&format!("multi{}", pad.len()));
        let e = |t: &str| entry(&format!("{t} 한글 사유"));
        let list: Vec<HistoryEntry> = ["4", "3", "2", "1", "0"].iter().map(|t| e(t)).collect();
        write_json(hot.clone(), &list).unwrap();
        let archive = crate::policy::history_archive_path(&hot);
        let mut raw =
            serde_json::to_string(&entry(&format!("f {}", "가".repeat(90_000)))).unwrap();
        raw.push_str(pad);
        raw.push('\n');
        for t in ["0", "1", "2"] {
            raw.push_str(&serde_json::to_string(&e(t)).unwrap());
            raw.push('\n');
        }
        fs::write(&archive, raw).unwrap();
        record_at(&hot, e("5"), 2).unwrap();
        let got: Vec<String> = crate::policy::read_sent_history(&hot, 100, "")
            .iter()
            .map(|x| x.detail.split(' ').next().unwrap().to_string())
            .collect();
        assert_eq!(got, ["5", "4", "3", "2", "1", "0"], "pad {pad}");
        let _ = fs::remove_dir_all(hot.parent().unwrap());
    }
}

// 보관 파일로 밀려난 기록에도 체인 확인 결과가 반영되며 깨진 UTF-8 줄은 원시 바이트로 유지된다.
#[test]
fn confirmation_reaches_archive_past_a_broken_line() {
    use crate::confirm::Verdict;
    let hot = temp_hot("confirm-archive");
    let archive = crate::policy::history_archive_path(&hot);
    let mut sent = entry("0xhash");
    sent.id = new_record_id();
    record_at(&hot, sent.clone(), 2).unwrap();
    fs::write(&archive, [0xEA, 0xB0, b'\n']).unwrap();
    for i in 0..3 {
        let mut e = entry(&i.to_string());
        e.id = new_record_id();
        record_at(&hot, e, 2).unwrap();
    }
    assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    let e = crate::policy::read_history_archive(&archive)
        .into_iter()
        .find(|e| e.id == sent.id)
        .unwrap();
    assert_eq!((e.status.as_str(), e.checked), ("reverted", true));
    assert!(fs::read(&archive)
        .unwrap()
        .starts_with(&[0xEA, 0xB0, b'\n']));
    assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 본 파일·보관 파일에 나뉜 동일 id 사본의 체인 확인 수렴 및 충돌 차단 규칙을 검증한다.
#[test]
fn split_copies_converge_without_contradiction() {
    use crate::confirm::Verdict;
    let hot = temp_hot("confirm-copies");
    let archive = crate::policy::history_archive_path(&hot);
    let line = |e: &HistoryEntry| format!("{}\n", serde_json::to_string(e).unwrap());
    let mut sent = entry("0xhash");
    sent.id = new_record_id();
    let mut done = sent.clone();
    done.status = "reverted".into();
    done.checked = true;
    // 보관 사본이 이미 같은 결말이면 본 파일 사본만 맞춘다.
    write_json(hot.clone(), &vec![sent.clone()]).unwrap();
    fs::write(&archive, line(&done)).unwrap();
    assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    assert_eq!(read_history_at(&hot)[0].status, "reverted");
    assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    // 다른 결말로 확인된 사본이 있으면 반영하지 않는다.
    write_json(hot.clone(), &vec![sent.clone()]).unwrap();
    let mut other = sent.clone();
    other.checked = true;
    fs::write(&archive, line(&other)).unwrap();
    assert!(!confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    assert_eq!(read_history_at(&hot)[0].status, "sent");
    // 둘 다 미확인이면 양쪽 모두 갱신한다.
    fs::write(&archive, line(&sent)).unwrap();
    assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    assert!(read_history_at(&hot)[0].checked);
    assert!(crate::policy::read_history_archive(&archive)[0].checked);
    // 보관 파일을 읽지 못해도 본 파일 사본은 갱신한다.
    write_json(hot.clone(), &vec![sent.clone()]).unwrap();
    fs::remove_file(&archive).unwrap();
    fs::create_dir_all(&archive).unwrap();
    assert!(confirm_at(&hot, &sent, Verdict::Reverted).unwrap());
    assert_eq!(read_history_at(&hot)[0].status, "reverted");
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 보관 파일 끝부분 읽기가 시간 창 전체를 덮는지 경계 조건을 검증한다.
#[test]
fn archive_tail_must_cover_window() {
    let at = |ts: u64| HistoryEntry {
        ts,
        ..Default::default()
    };
    let now = 10_000;
    assert!(archive_covers_window(&[], true, now, 600));
    assert!(!archive_covers_window(&[at(now - 100), at(now - 5)], false, now, 600));
    assert!(!archive_covers_window(&[], false, now, 600));
    assert!(!archive_covers_window(&[at(now - 600), at(now - 5)], false, now, 600));
    assert!(archive_covers_window(&[at(now - 601), at(now - 5)], false, now, 600));
}

// archive_tail_checked 가 파일 없음·읽기 실패·손상 줄·256KB 절단 첫 줄을 정확히 구분한다.
#[test]
fn archive_tail_checked_separates_missing_from_unreadable() {
    let dir = std::env::temp_dir().join(format!("kura-archive-{}-{}", std::process::id(), now_secs()));
    fs::create_dir_all(&dir).unwrap();
    let (v, whole) = archive_tail_checked(&dir.join("none.jsonl")).unwrap();
    assert!(v.is_empty() && whole);
    let blocked = dir.join("blocked.jsonl");
    fs::create_dir_all(&blocked).unwrap();
    assert!(archive_tail_checked(&blocked).is_err());
    let small = dir.join("small.jsonl");
    let one = HistoryEntry {
        ts: 1,
        status: "sent".into(),
        ..Default::default()
    };
    fs::write(&small, format!("{}\n", serde_json::to_string(&one).unwrap())).unwrap();
    let (v, whole) = archive_tail_checked(&small).unwrap();
    assert_eq!(v.len(), 1);
    assert!(whole);
    // 손상 줄은 엄격 읽기(archive_tail_checked)에서만 오류.
    let line = serde_json::to_string(&one).unwrap();
    let broken = dir.join("broken.jsonl");
    fs::write(&broken, format!("{line}\n{{\"ts\":2,\"sta\n{line}\n")).unwrap();
    assert!(archive_tail_checked(&broken).is_err());
    assert_eq!(archive_tail(&broken).len(), 2);
    fs::write(&broken, format!("{{\"ts\"\n{line}\n")).unwrap();
    assert!(archive_tail_checked(&broken).is_err());
    // 256KB 절단 경계의 첫 줄은 반쪽 줄로 허용.
    let big = dir.join("big.jsonl");
    let mut body = String::new();
    while body.len() < 300 * 1024 {
        body.push_str(&line);
        body.push('\n');
    }
    fs::write(&big, &body).unwrap();
    let (v, whole) = archive_tail_checked(&big).unwrap();
    assert!(!whole && !v.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

// 10분 창 내 동일 결제 판정(상태·주소 대소문자·금액 수치·파싱 불가 금액 보수 처리)을 검증한다.
#[test]
fn same_payment_within_window() {
    let parse = |a: &str| crate::limits::parse_usdc_nonneg(a, 6).ok();
    let rec = |ts: u64, status: &str, to: &str, amount: &str| HistoryEntry {
        ts,
        token: "USDC".into(),
        to: to.into(),
        amount: amount.into(),
        status: status.into(),
        ..Default::default()
    };
    let now = 10_000;
    let hit = |list: &[HistoryEntry], amount: &str| {
        last_same_payment(list, "USDC", "0xAbC", amount, now, 600, parse)
    };
    assert_eq!(
        hit(&[rec(now - 30, "sent", "0xabc", "0.01")], "0.010"),
        Some(30)
    );
    for s in ["signed", "settled", "unknown", "settle_failed"] {
        assert_eq!(
            hit(&[rec(now - 5, s, "0xabc", "0.01")], "0.01"),
            Some(5),
            "{s}"
        );
    }
    for s in [
        "blocked",
        "failed",
        "reverted",
        "expired",
        "received",
    ] {
        assert_eq!(
            hit(&[rec(now - 5, s, "0xabc", "0.01")], "0.01"),
            None,
            "{s}"
        );
    }
    assert_eq!(
        hit(&[rec(now - 601, "sent", "0xabc", "0.01")], "0.01"),
        None
    );
    assert_eq!(
        hit(&[rec(now - 600, "sent", "0xabc", "0.01")], "0.01"),
        Some(600)
    );
    assert_eq!(hit(&[rec(now - 5, "sent", "0xabc", "0.02")], "0.01"), None);
    assert_eq!(hit(&[rec(now - 5, "sent", "0xabc", "abc")], "0.01"), Some(5));
    assert_eq!(hit(&[rec(now - 5, "sent", "0xabd", "0.01")], "0.01"), None);
    let mut eth = rec(now - 5, "sent", "0xabc", "0.01");
    eth.token = "ETH".into();
    assert_eq!(hit(&[eth], "0.01"), None);
    assert_eq!(
        hit(
            &[
                rec(now - 400, "sent", "0xabc", "0.01"),
                rec(now - 90, "unknown", "0xABC", "0.01")
            ],
            "0.01"
        ),
        Some(90)
    );
}

// 고유 id 가 있는 동일 필드 연속 기록은 보관 파일 중복 제거에서 건너뛰지 않는다.
#[test]
fn identical_records_with_ids_are_not_skipped() {
    let hot = temp_hot("same");
    let same = || {
        let mut e = entry("같은 사유");
        e.id = new_record_id();
        e
    };
    for _ in 0..6 {
        record_at(&hot, same(), 2).unwrap();
    }
    assert_eq!(crate::policy::read_sent_history(&hot, 100, "").len(), 6);
    let old = temp_hot("same-old");
    for _ in 0..6 {
        record_at(&old, entry("같은 사유"), 2).unwrap();
    }
    assert!(crate::policy::read_sent_history(&old, 100, "").len() < 6);
    let _ = fs::remove_dir_all(hot.parent().unwrap());
    let _ = fs::remove_dir_all(old.parent().unwrap());
}

// 소유 주소가 다른 기록은 숨기고 소유자가 빈 구기록은 유지한다(대소문자 무시).
#[test]
fn other_owners_records_are_hidden() {
    let hot = temp_hot("owner");
    let by = |tag: &str, from: &str| {
        let mut e = entry(tag);
        e.from = from.into();
        e.id = new_record_id();
        e
    };
    record_at(&hot, by("old-seed", "0xAAAA"), 2).unwrap();
    record_at(&hot, by("legacy", ""), 2).unwrap();
    record_at(&hot, by("mine-1", "0xbbbb"), 2).unwrap();
    record_at(&hot, by("mine-2", "0xBBBB"), 2).unwrap();
    assert_eq!(
        tags(&crate::policy::read_sent_history(&hot, 100, "0xBbBb")),
        ["mine-2", "mine-1", "legacy"]
    );
    assert_eq!(crate::policy::read_sent_history(&hot, 100, "").len(), 4);
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 최근 10분 내 손상 내역 파일이 격리됐으면 중복 검사에서 사람 승인을 요구한다.
#[test]
fn recently_set_aside_history_needs_a_human() {
    let hot = temp_hot("aside");
    let dir = hot.parent().unwrap().to_path_buf();
    let stem = hot.file_stem().unwrap().to_string_lossy().into_owned();
    let now = 100_000;
    assert!(!set_aside_recently(&hot, now, 600));
    fs::write(dir.join(format!("{stem}.broken.{}.json", now - 700)), "x").unwrap();
    assert!(!set_aside_recently(&hot, now, 600));
    fs::write(dir.join(format!("{stem}.broken.{}.json", now - 30)), "x").unwrap();
    assert!(set_aside_recently(&hot, now, 600));
    let _ = fs::remove_dir_all(&dir);
}

// 손상된 본 파일은 덮어쓰지 않고 `.broken.` 파일로 격리한 뒤 새로 시작한다.
#[test]
fn broken_history_is_set_aside_not_overwritten() {
    let hot = temp_hot("broken");
    fs::write(&hot, "[{\"ts\":1,").unwrap();
    record_at(&hot, entry("new"), 3).unwrap();
    assert_eq!(tags(&read_history_at(&hot)), ["new"]);
    let aside: Vec<_> = fs::read_dir(hot.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".broken."))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(fs::read_to_string(aside[0].path()).unwrap(), "[{\"ts\":1,");
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 보관 파일로 이동한 "signed" 항목에도 x402 정산이 반영된다.
#[test]
fn settlement_reaches_archived_signed_entry() {
    let hot = temp_hot("settle-archive");
    let mut signed = entry("0xnonce");
    signed.status = "signed".into();
    record_at(&hot, signed, 2).unwrap();
    for i in 0..3 {
        record_at(&hot, entry(&i.to_string()), 2).unwrap();
    }
    let archive = crate::policy::history_archive_path(&hot);
    let s = Settlement {
        nonce: "0xnonce".into(),
        tx: "0xsettle".into(),
        success: true,
    };
    let mut pending = vec![&s];
    assert_eq!(settle_in_archive(&archive, &mut pending).unwrap(), 1);
    assert!(pending.is_empty());
    let all = crate::policy::read_sent_history(&hot, 100, "");
    let got = all.iter().find(|e| e.detail == "0xnonce").unwrap();
    assert_eq!(
        (got.status.as_str(), got.settle_tx.as_str()),
        ("settled", "0xsettle")
    );
    assert_eq!(all.len(), 4);
    let none = hot.with_file_name("nope.archive.jsonl");
    assert_eq!(settle_in_archive(&none, &mut vec![&s]).unwrap(), 0);
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 보관 파일 쓰기 실패 시 초과 항목을 버리지 않고 본 파일에 유지한다.
#[test]
fn archive_failure_keeps_everything_in_hot() {
    let hot = temp_hot("nofail");
    fs::create_dir_all(crate::policy::history_archive_path(&hot)).unwrap();
    for i in 0..5 {
        record_at(&hot, entry(&i.to_string()), 3).unwrap();
    }
    assert_eq!(tags(&read_history_at(&hot)), ["4", "3", "2", "1", "0"]);
    let _ = fs::remove_dir_all(hot.parent().unwrap());
}

// 거래 내역 항목 JSON 직렬화·역직렬화 왕복을 검증한다.
#[test]
fn history_entry_roundtrip() {
    let e = HistoryEntry {
        ts: 123,
        token: "ETH".into(),
        to: "0xabc".into(),
        amount: "0.01".into(),
        status: "blocked".into(),
        detail: "긴급 잠금".into(),
        settle_tx: String::new(),
        ..Default::default()
    };
    let json = serde_json::to_string(&e).unwrap();
    let back: HistoryEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(back.ts, 123);
    assert_eq!(back.status, "blocked");
    assert_eq!(back.detail, "긴급 잠금");
}

// settle_tx 필드가 없는 구버전 내역 JSON 이 무손실 로드된다.
#[test]
fn old_history_without_settle_tx_loads() {
    let old = r#"{"ts":1,"token":"USDC","to":"0xabc","amount":"0.01","status":"signed","detail":"0xnonce"}"#;
    let e: HistoryEntry = serde_json::from_str(old).unwrap();
    assert_eq!(e.status, "signed");
    assert_eq!(e.settle_tx, "");
}

// x402 정산이 매칭되는 "signed" 항목만 한 번 갱신한다.
#[test]
fn apply_settlement_updates_matching_signed_entry() {
    let mut list = vec![
        HistoryEntry {
            ts: 1,
            token: "USDC".into(),
            to: "0xpay".into(),
            amount: "0.01".into(),
            status: "signed".into(),
            detail: "0xNONCE".into(),
            settle_tx: String::new(),
            ..Default::default()
        },
        HistoryEntry {
            ts: 2,
            token: "USDC".into(),
            to: "0xother".into(),
            amount: "0.5".into(),
            status: "sent".into(),
            detail: "0xtxhash".into(),
            settle_tx: String::new(),
            ..Default::default()
        },
    ];
    let ok = Settlement {
        nonce: "0xNONCE".into(),
        tx: "0xSETTLE".into(),
        success: true,
    };
    assert!(apply_settlement(&mut list, &ok));
    assert_eq!(list[0].status, "settled");
    assert_eq!(list[0].settle_tx, "0xSETTLE");
    assert_eq!(list[1].status, "sent");

    assert!(!apply_settlement(&mut list, &ok));

    let miss = Settlement {
        nonce: "0xZZZ".into(),
        tx: "0xT".into(),
        success: true,
    };
    assert!(!apply_settlement(&mut list, &miss));

    let mut list2 = vec![HistoryEntry {
        ts: 1,
        token: "USDC".into(),
        to: "0xpay".into(),
        amount: "0.01".into(),
        status: "signed".into(),
        detail: "0xN2".into(),
        settle_tx: String::new(),
        ..Default::default()
    }];
    let fail = Settlement {
        nonce: "0xN2".into(),
        tx: "0xT2".into(),
        success: false,
    };
    assert!(apply_settlement(&mut list2, &fail));
    assert_eq!(list2[0].status, "settle_failed");
}

// read_history_checked 가 파일 없음·정상·손상·읽기 불가를 단일 읽기로 정확히 구분한다.
#[test]
fn read_history_checked_distinguishes_missing_loaded_and_unreadable() {
    let dir = std::env::temp_dir().join(format!("kura-hist-checked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("history.json");
    assert_eq!(read_history_checked(&p), HistoryRead::Missing);
    fs::write(&p, "[]").unwrap();
    assert_eq!(read_history_checked(&p), HistoryRead::Loaded(Vec::new()));
    let one = entry("ok");
    write_json(p.clone(), &vec![one.clone()]).unwrap();
    assert_eq!(read_history_checked(&p), HistoryRead::Loaded(vec![one]));
    fs::write(&p, "[{ 반쪽").unwrap();
    assert_eq!(read_history_checked(&p), HistoryRead::Unreadable);
    let blocked = dir.join("dir.json");
    fs::create_dir_all(&blocked).unwrap();
    assert_eq!(read_history_checked(&blocked), HistoryRead::Unreadable);
    let _ = fs::remove_dir_all(&dir);
}

fn claimed_files(dir: &std::path::Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".x402_settlements.json.claimed."))
        })
        .collect()
}

// 계정 열거 실패·경로 계산 실패·본 파일 손상 시 미매칭 정산의 소비 파일을 보존해 다음 폴링에서 복구한다.
#[test]
fn settlements_preserved_when_scan_incomplete_or_unreadable() {
    let dir = std::env::temp_dir().join(format!("kura-settle-incomplete-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sp = dir.join("x402_settlements.json");
    let h0 = dir.join("h-0.json");
    let h1 = dir.join("h-1.json");
    record_at(&h0, entry("0xother"), 10).unwrap();
    let mut s1 = entry("0xN1");
    s1.status = "signed".into();
    record_at(&h1, s1, 10).unwrap();

    // 비활성 계정 열거 실패 시 미매칭 정산이 남으면 소비 파일을 유지한다.
    fs::write(&sp, r#"[{"nonce":"0xN1","tx":"0xTX1","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0], true, |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 0);
    assert_eq!(claimed_files(&dir).len(), 1);

    // 계정 열거가 복구되면 남겨 둔 소비 파일을 이어서 반영하고 삭제한다.
    let applied = apply_settlements_in(&sp, &[0, 1], false, |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 1);
    assert!(claimed_files(&dir).is_empty());
    let list1 = read_history_at(&h1);
    assert_eq!(
        (list1[0].status.as_str(), list1[0].settle_tx.as_str()),
        ("settled", "0xTX1")
    );

    // 경로 계산 실패 시 미매칭 정산이 남으면 소비 파일을 유지한다.
    let mut s2 = entry("0xN2");
    s2.status = "signed".into();
    record_at(&h1, s2, 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xN2","tx":"0xTX2","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], false, |i| {
        if i == 1 {
            Err("path error".into())
        } else {
            Ok(dir.join(format!("h-{i}.json")))
        }
    });
    assert_eq!(applied, 0);
    assert_eq!(claimed_files(&dir).len(), 1);

    // 본 파일이 손상(Unreadable)이면 다른 계정에서 매칭되더라도 소비 파일을 유지한다.
    fs::write(&h0, "[{ 손상").unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], false, |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 1);
    assert_eq!(claimed_files(&dir).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

// 모든 계정을 정상 탐색한 뒤 단순 미매칭만 남은 경우에는 소비 파일을 정상 삭제한다.
#[test]
fn unmatched_settlements_dropped_when_all_accounts_scanned() {
    let dir = std::env::temp_dir().join(format!("kura-settle-miss-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sp = dir.join("x402_settlements.json");
    record_at(&dir.join("h-0.json"), entry("0xa"), 10).unwrap();
    record_at(&dir.join("h-1.json"), entry("0xb"), 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xGHOST","tx":"0xTX","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], false, |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 0);
    assert!(claimed_files(&dir).is_empty());
    assert!(!sp.exists());
    let _ = fs::remove_dir_all(&dir);
}

// 계정 열거가 실패했더라도 활성 계정에서 모든 정산이 매칭되면 소비 파일을 정상 삭제한다.
#[test]
fn settlements_dropped_when_active_matches_all_despite_incomplete_scan() {
    let dir = std::env::temp_dir().join(format!("kura-settle-active-hit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sp = dir.join("x402_settlements.json");
    let h0 = dir.join("h-0.json");
    let mut s0 = entry("0xN0");
    s0.status = "signed".into();
    record_at(&h0, s0, 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xN0","tx":"0xTX0","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0], true, |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 1);
    assert!(claimed_files(&dir).is_empty());
    let list0 = read_history_at(&h0);
    assert_eq!(
        (list0[0].status.as_str(), list0[0].settle_tx.as_str()),
        ("settled", "0xTX0")
    );
    let _ = fs::remove_dir_all(&dir);
}

// get_history_for 는 활성 계정 조회 실패·빈 주소 시 오류를 반환해 소유자 필터 해제를 막는다.
#[test]
fn get_history_for_rejects_missing_or_empty_account_and_filters_by_owner() {
    let dir = std::env::temp_dir().join(format!("kura-get-hist-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let h1 = dir.join("h-1.json");
    let mut mine = entry("RPC 오류: https://base.alchemy.com/v2/SECRET");
    mine.from = "0xACC1".into();
    mine.id = "m1".into();
    let mut other = entry("other-owner");
    other.from = "0xOTHER".into();
    other.id = "o1".into();
    record_at(&h1, other, 10).unwrap();
    record_at(&h1, mine, 10).unwrap();

    // 활성 계정 조회 실패 시 경로 계산이나 소유자 없는 폴백 없이 즉시 오류를 반환한다.
    let err = get_history_for(
        10,
        Err("wallet unreadable".into()),
        |_| panic!("계정 조회 실패 시 경로를 열면 안 됨"),
        || panic!("계정 조회 실패 시 입금을 읽으면 안 됨"),
    );
    assert!(err.is_err());

    // 주소가 비어 있으면 소유자 필터가 풀리므로 오류를 반환한다.
    let empty_acc = crate::wallet::Account {
        index: 0,
        address: "   ".into(),
        label: String::new(),
    };
    let err = get_history_for(
        10,
        Ok(empty_acc),
        |_| panic!("빈 주소로 경로를 열면 안 됨"),
        Vec::new,
    );
    assert!(err.is_err());

    // 정상 활성 계정은 해당 계정 파일만 읽고 소유자 필터와 URL 마스킹을 적용한다.
    let acc1 = crate::wallet::Account {
        index: 1,
        address: "0xacc1".into(),
        label: String::new(),
    };
    let got = get_history_for(
        10,
        Ok(acc1),
        |idx| {
            assert_eq!(idx, 1);
            Ok(h1.clone())
        },
        Vec::new,
    )
    .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "m1");
    assert_eq!(got[0].detail, "RPC 오류: [RPC]");
    let _ = fs::remove_dir_all(&dir);
}

// 자율 결제 중복 검사는 본 파일 단일 읽기로 없음·정상·손상을 정확히 분기한다.
#[test]
fn repeat_single_read_handles_missing_loaded_and_unreadable() {
    let dir = std::env::temp_dir().join(format!("kura-repeat-checked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let hot = dir.join("history-8453.json");
    let now = 10_000;

    // 본 파일 없음: 빈 목록으로 판정 함수에 전달된다.
    assert!(!needs_human_for_repeat_at(&hot, now, Vec::new(), |list| {
        assert!(list.is_empty());
        false
    }));

    // 본 파일 정상: 파싱된 목록이 그대로 판정 함수에 전달된다.
    record_at(&hot, entry("loaded"), 10).unwrap();
    assert!(needs_human_for_repeat_at(&hot, now, Vec::new(), |list| {
        tags(&list) == ["loaded"]
    }));

    // 본 파일 손상: 판정 함수를 호출하지 않고 즉시 사람 승인(true)으로 차단한다.
    fs::write(&hot, "[{ broken").unwrap();
    assert!(needs_human_for_repeat_at(&hot, now, Vec::new(), |_| {
        panic!("손상된 파일은 판정 전에 차단해야 함")
    }));
    let _ = fs::remove_dir_all(&dir);
}

// 내역 출력 시 detail 에 남아 있는 RPC URL 과 API 키가 `[RPC]` 로 마스킹된다.
#[test]
fn get_history_redacts_leaked_url_in_detail() {
    let list = vec![HistoryEntry {
        ts: 1,
        token: "ETH".into(),
        to: "0xabc".into(),
        amount: "0".into(),
        status: "failed".into(),
        detail: "RPC 연결 실패: https://base.alchemy.com/v2/LEAKEDKEY".into(),
        settle_tx: String::new(),
        ..Default::default()
    }];
    let out = redact_details(list);
    assert!(
        !out[0].detail.contains("LEAKEDKEY"),
        "키가 남음: {}",
        out[0].detail
    );
    assert_eq!(out[0].detail, "RPC 연결 실패: [RPC]");
}

// 본 내역 파일 저장(`write_json`)이 실패하면 반영 건수를 증가시키지 않고 정산 파일을 보존한다.
#[test]
fn settlement_write_failure_does_not_increment_applied_count() {
    let dir = std::env::temp_dir().join(format!("kura-settle-wf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let hist = dir.join("history.json");
    write_json(
        hist.clone(),
        &vec![HistoryEntry {
            ts: 1,
            token: "USDC".into(),
            to: "0xto".into(),
            amount: "1".into(),
            status: "signed".into(),
            detail: "0xnonce-wf".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let settle_path = dir.join("x402_settlements.json");
    fs::write(
        &settle_path,
        r#"[{"nonce":"0xnonce-wf","tx":"0x1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff","success":true}]"#,
    )
    .unwrap();

    crate::store::fault::fail_next_atomic();
    let applied = apply_settlements_in(&settle_path, &[0], false, |_| Ok(hist.clone()));

    assert_eq!(applied, 0, "쓰기 실패 시 반영 건수를 올리면 안 된다");
    let claimed_left = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().contains(".claimed."));
    assert!(claimed_left, "쓰기 실패 시 정산 파일을 보존해야 한다");

    // 다음 시도에서 저장이 성공하면 정상 반영(1건)되고 정산 파일이 정리된다.
    let applied2 = apply_settlements_in(&settle_path, &[0], false, |_| Ok(hist.clone()));
    assert_eq!(applied2, 1);
    let _ = fs::remove_dir_all(&dir);
}
