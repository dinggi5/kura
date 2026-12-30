// 거래 내역 보관·중복 결제 감지·온체인 확인·x402 정산 반영 단위 테스트.

use super::archive::{archive_tail, archive_tail_checked};
use super::pending::{
    claim_settlements, PendingSettlement as Settlement, PendingStore, Retry, PENDING_MAX_ENTRIES,
    PENDING_TTL_SECS,
};
use super::repeat::{
    archive_covers_window, last_same_payment, recent_in_memory, set_aside_recently,
};
use super::settle::{
    apply_settlement, apply_settlements_in as scan, confirm_at, settle_in_archive, ApplyResult,
    Scope,
};
use super::*;

const SCOPE: Scope<'static> = Scope {
    root: "root",
    address: "root",
};

fn apply_settlements_in(
    inbox: &Path,
    indices: &[u32],
    path_for: impl Fn(u32) -> Result<PathBuf, String>,
) -> u32 {
    let accounts = indices
        .iter()
        .map(|&index| crate::policy::Account {
            index,
            address: "root".into(),
            label: String::new(),
        })
        .collect();
    scan(
        inbox,
        &inbox.with_file_name("x402_pending.json"),
        &mut Retry::default(),
        || accounts,
        path_for,
    )
}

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
    assert!(matches!(
        record_at_with(&hot, entry("a"), 10, true),
        Err(RecordError::NotWritten(_))
    ));
    assert_eq!(tags(&read_history_at(&hot)), ["old"]);
    next(Fail::NotDurable);
    assert!(matches!(
        record_at_with(&hot, entry("b"), 10, true),
        Err(RecordError::InPlace(_))
    ));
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
    assert_eq!(
        (j2.len(), j2[0].status.as_str(), j2[0].detail.as_str()),
        (1, "failed", "x")
    );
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
        let mut raw = serde_json::to_string(&entry(&format!("f {}", "가".repeat(90_000)))).unwrap();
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
    assert!(!archive_covers_window(
        &[at(now - 100), at(now - 5)],
        false,
        now,
        600
    ));
    assert!(!archive_covers_window(&[], false, now, 600));
    assert!(!archive_covers_window(
        &[at(now - 600), at(now - 5)],
        false,
        now,
        600
    ));
    assert!(archive_covers_window(
        &[at(now - 601), at(now - 5)],
        false,
        now,
        600
    ));
}

// archive_tail_checked 가 파일 없음·읽기 실패·손상 줄·256KB 절단 첫 줄을 정확히 구분한다.
#[test]
fn archive_tail_checked_separates_missing_from_unreadable() {
    let dir = std::env::temp_dir().join(format!(
        "kura-archive-{}-{}",
        std::process::id(),
        now_secs()
    ));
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
    fs::write(
        &small,
        format!("{}\n", serde_json::to_string(&one).unwrap()),
    )
    .unwrap();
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
    for s in ["blocked", "failed", "reverted", "expired", "received"] {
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
    assert_eq!(
        hit(&[rec(now - 5, "sent", "0xabc", "abc")], "0.01"),
        Some(5)
    );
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
        ..Default::default()
    };
    let mut pending = vec![s.clone()];
    assert_eq!(settle_in_archive(&archive, &mut pending, SCOPE).unwrap(), 1);
    assert!(pending.is_empty());
    let all = crate::policy::read_sent_history(&hot, 100, "");
    let got = all.iter().find(|e| e.detail == "0xnonce").unwrap();
    assert_eq!(
        (got.status.as_str(), got.settle_tx.as_str()),
        ("settled", "0xsettle")
    );
    assert_eq!(all.len(), 4);
    let none = hot.with_file_name("nope.archive.jsonl");
    assert_eq!(settle_in_archive(&none, &mut vec![s], SCOPE).unwrap(), 0);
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
        ..Default::default()
    };
    assert_eq!(
        apply_settlement(&mut list, &ok, SCOPE),
        ApplyResult::Changed
    );
    assert_eq!(list[0].status, "settled");
    assert_eq!(list[0].settle_tx, "0xSETTLE");
    assert_eq!(list[1].status, "sent");

    assert_eq!(
        apply_settlement(&mut list, &ok, SCOPE),
        ApplyResult::AlreadyApplied
    );

    let miss = Settlement {
        nonce: "0xZZZ".into(),
        tx: "0xT".into(),
        success: true,
        ..Default::default()
    };
    assert_eq!(
        apply_settlement(&mut list, &miss, SCOPE),
        ApplyResult::Unmatched
    );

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
        ..Default::default()
    };
    assert_eq!(
        apply_settlement(&mut list2, &fail, SCOPE),
        ApplyResult::Changed
    );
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
            p.file_name().is_some_and(|n| {
                n.to_string_lossy()
                    .starts_with(".x402_settlements.json.claimed.")
            })
        })
        .collect()
}

// 계정 내역을 다시 읽을 수 있을 때까지 미매칭 정산을 대기 목록에 보관한다.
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

    let pending = dir.join("x402_pending.json");
    fs::write(&sp, r#"[{"nonce":"0xN1","tx":"0xTX1","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0], |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 0);
    assert!(claimed_files(&dir).is_empty());
    assert_eq!(PendingStore::load(&pending).unwrap().entries.len(), 1);

    // 계정을 다시 읽을 수 있으면 대기 중인 정산을 반영한다.
    let applied = apply_settlements_in(&sp, &[0, 1], |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 1);
    assert!(claimed_files(&dir).is_empty());
    let list1 = read_history_at(&h1);
    assert_eq!(
        (list1[0].status.as_str(), list1[0].settle_tx.as_str()),
        ("settled", "0xTX1")
    );

    let mut s2 = entry("0xN2");
    s2.status = "signed".into();
    record_at(&h1, s2, 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xN2","tx":"0xTX2","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], |i| {
        if i == 1 {
            Err("path error".into())
        } else {
            Ok(dir.join(format!("h-{i}.json")))
        }
    });
    assert_eq!(applied, 0);
    assert!(claimed_files(&dir).is_empty());
    assert_eq!(PendingStore::load(&pending).unwrap().entries.len(), 1);

    fs::write(&h0, "[{ 손상").unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 1);
    assert!(claimed_files(&dir).is_empty());
    assert!(!pending.exists());
    let _ = fs::remove_dir_all(&dir);
}

// 원본을 지운 뒤에도 매칭되지 않은 정산은 남아 있어야 한다.
#[test]
fn unmatched_settlements_retained_when_all_accounts_scanned() {
    let dir = std::env::temp_dir().join(format!("kura-settle-miss-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sp = dir.join("x402_settlements.json");
    record_at(&dir.join("h-0.json"), entry("0xa"), 10).unwrap();
    record_at(&dir.join("h-1.json"), entry("0xb"), 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xGHOST","tx":"0xTX","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0, 1], |i| Ok(dir.join(format!("h-{i}.json"))));
    assert_eq!(applied, 0);
    assert!(claimed_files(&dir).is_empty());
    assert!(!sp.exists());
    let pending = PendingStore::load(&dir.join("x402_pending.json")).unwrap();
    assert_eq!(pending.entries.len(), 1);
    assert_eq!(pending.entries[0].nonce, "0xGHOST");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settlements_consumed_when_active_matches_all() {
    let dir = std::env::temp_dir().join(format!("kura-settle-active-hit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sp = dir.join("x402_settlements.json");
    let h0 = dir.join("h-0.json");
    let mut s0 = entry("0xN0");
    s0.status = "signed".into();
    record_at(&h0, s0, 10).unwrap();
    fs::write(&sp, r#"[{"nonce":"0xN0","tx":"0xTX0","success":true}]"#).unwrap();
    let applied = apply_settlements_in(&sp, &[0], |i| Ok(dir.join(format!("h-{i}.json"))));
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

    assert!(corpus::read_disk(&hot, now, false).unwrap().is_empty());
    record_at(&hot, entry("loaded"), 10).unwrap();
    assert_eq!(
        tags(&corpus::read_disk(&hot, now, false).unwrap()),
        ["loaded"]
    );
    fs::write(&hot, "[{ broken").unwrap();
    assert!(corpus::read_disk(&hot, now, false).is_err());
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

// 내역 쓰기에 실패한 정산은 다음에 다시 반영할 수 있도록 보관한다.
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
    let applied = apply_settlements_in(&settle_path, &[0], |_| Ok(hist.clone()));

    assert_eq!(applied, 0, "쓰기 실패 시 반영 건수를 올리면 안 된다");
    assert!(claimed_files(&dir).is_empty());
    let store = PendingStore::load(&dir.join("x402_pending.json")).unwrap();
    assert_eq!(store.entries[0].nonce, "0xnonce-wf");

    let applied2 = apply_settlements_in(&settle_path, &[0], |_| Ok(hist.clone()));
    assert_eq!(applied2, 1);
    let _ = fs::remove_dir_all(&dir);
}

fn signed(nonce: &str, sender: &str, root: &str) -> HistoryEntry {
    HistoryEntry {
        status: "signed".into(),
        from: sender.into(),
        spend_owner: Some(root.into()),
        ..entry(nonce)
    }
}

fn account(index: u32, address: &str) -> crate::policy::Account {
    crate::policy::Account {
        index,
        address: address.into(),
        label: String::new(),
    }
}

fn run_scan(dir: &Path, retry: &mut Retry, accounts: Vec<crate::policy::Account>) -> u32 {
    scan(
        &dir.join("x402_settlements.json"),
        &dir.join("x402_pending.json"),
        retry,
        || accounts,
        |i| Ok(dir.join(format!("h-{i}.json"))),
    )
}

#[test]
fn quarantined_history_restored_without_another_report() {
    let dir = crate::store::test_dir::use_temp("restore-broken");
    let hot = dir.0.join("h-0.json");
    let pending = dir.0.join("x402_pending.json");
    let mut retry = Retry::default();
    let mut tick = || run_scan(&dir.0, &mut retry, vec![account(0, "A")]);
    fs::write(&hot, "[{").unwrap();
    record_at(&hot, entry("other"), 10).unwrap();
    assert!(fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .any(|f| f.file_name().to_string_lossy().contains(".broken.")));
    fs::write(
        dir.0.join("x402_settlements.json"),
        r#"[{"nonce":"n","tx":"tx","success":true}]"#,
    )
    .unwrap();
    assert_eq!(tick(), 0);
    assert!(claimed_files(&dir.0).is_empty());
    assert_eq!(PendingStore::load(&pending).unwrap().entries.len(), 1);
    record_at(&hot, signed("n", "A", "A"), 10).unwrap();
    assert_eq!(tick(), 1);
    assert_eq!(read_history_at(&hot)[0].settle_tx, "tx");
    assert_eq!(tick(), 0);
    assert!(!pending.exists());
}

#[test]
fn restored_subaccount_retries_archived_report_on_registration() {
    let dir = crate::store::test_dir::use_temp("restore-account");
    let hot = dir.0.join("h-1.json");
    let archive = crate::policy::history_archive_path(&hot);
    append_archive(&archive, &[signed("n", "sub", "A")]).unwrap();
    let mut retry = Retry::default();
    fs::write(
        dir.0.join("x402_settlements.json"),
        r#"[{"nonce":"N","tx":"tx","success":true,"authorizer":"SUB","root_owner":"a"}]"#,
    )
    .unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 0);
    assert_eq!(archive_tail(&archive)[0].status, "signed");
    fs::write(dir.0.join("wallet.enc"), "updated").unwrap();
    assert_eq!(
        run_scan(&dir.0, &mut retry, vec![account(0, "A"), account(1, "sub")]),
        1
    );
    assert_eq!(archive_tail(&archive)[0].status, "settled");
    assert!(!dir.0.join("x402_pending.json").exists());
}

#[test]
fn reports_stay_with_their_seed_on_round_trip() {
    let dir = crate::store::test_dir::use_temp("settlement-owner");
    let mut retry = Retry::default();
    let hot = dir.0.join("h-0.json");
    let pending = dir.0.join("x402_pending.json");
    fs::write(
        dir.0.join("x402_settlements.json"),
        r#"[{"nonce":"N","tx":"tx","success":true,"authorizer":"a","root_owner":"A"}]"#,
    )
    .unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 0);
    let original = PendingStore::load(&pending).unwrap().entries;
    record_at(&hot, signed("N", "B", "B"), 10).unwrap();
    record_at(&hot, signed("N", "A", "A"), 10).unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "B")]), 0);
    assert!(read_history_at(&hot).iter().all(|e| e.status == "signed"));
    assert_eq!(PendingStore::load(&pending).unwrap().entries, original);
    fs::write(dir.0.join("wallet.enc"), "A").unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 1);
    let rows = read_history_at(&hot);
    assert_eq!((&*rows[0].status, &*rows[1].status), ("settled", "signed"));
    assert!(!pending.exists());
}

#[test]
fn pending_dedup_precedes_expiry_and_preserves_distinct_reports() {
    let dir = crate::store::test_dir::use_temp("pending-ttl");
    let path = dir.0.join("x402_pending-8453.json");
    let mut store = PendingStore::load(&path).unwrap();
    let report = Settlement {
        first_seen: 100,
        nonce: "N".into(),
        tx: "TX".into(),
        success: true,
        authorizer: Some("SUB".into()),
        root_owner: Some("ROOT".into()),
        receipt: None,
    };
    let later = Settlement {
        first_seen: 200,
        nonce: "n".into(),
        tx: "tx".into(),
        success: true,
        authorizer: Some("sub".into()),
        root_owner: Some("root".into()),
        receipt: None,
    };
    store.merge(vec![later.clone(), report.clone()], 200);
    store.save(&path).unwrap();
    let mut store = PendingStore::load(&path).unwrap();
    store.merge(vec![later.clone()], 100 + PENDING_TTL_SECS);
    assert_eq!(store.entries, [report]);
    store.merge(vec![later.clone()], 101 + PENDING_TTL_SECS);
    assert!(store.entries.is_empty());
    store.merge(
        vec![
            later.clone(),
            Settlement {
                success: false,
                ..later.clone()
            },
            Settlement {
                tx: "other".into(),
                ..later.clone()
            },
            Settlement {
                authorizer: None,
                ..later.clone()
            },
            Settlement {
                root_owner: None,
                ..later.clone()
            },
        ],
        200,
    );
    assert_eq!(store.entries.len(), 5);
}

#[test]
fn pending_cap_evicts_oldest_then_smallest_nonce() {
    let dir = crate::store::test_dir::use_temp("pending-cap");
    let path = dir.0.join("x402_pending.json");
    let mut store = PendingStore::load(&path).unwrap();
    let reports = (0..PENDING_MAX_ENTRIES + 2)
        .rev()
        .map(|i| Settlement {
            nonce: format!("{i:04}"),
            first_seen: if i == 900 { 1 } else { 2 },
            ..Default::default()
        })
        .collect();
    store.merge(reports, 3);
    store.save(&path).unwrap();
    let entries = PendingStore::load(&path).unwrap().entries;
    assert_eq!(entries.len(), PENDING_MAX_ENTRIES);
    assert_eq!(entries[0].nonce, "0001");
    assert!(!entries.iter().any(|s| s.nonce == "0900"));
}

#[test]
fn checked_and_canceled_history_resists_late_reports() {
    let mut s = Settlement {
        nonce: "n".into(),
        tx: "tx".into(),
        success: true,
        ..Default::default()
    };
    for (status, checked) in [
        ("canceled", true),
        ("canceled", false),
        ("expired", true),
        ("settled", true),
        ("signed", true),
    ] {
        let row = HistoryEntry {
            status: status.into(),
            checked,
            ..signed("n", "root", "root")
        };
        let mut list = [row.clone()];
        assert_eq!(
            apply_settlement(&mut list, &s, SCOPE),
            ApplyResult::Conflict
        );
        assert_eq!(list, [row]);
    }
    let mut list = [signed("n", "root", "root")];
    s.authorizer = Some("foreign".into());
    assert_eq!(
        apply_settlement(&mut list, &s, SCOPE),
        ApplyResult::Unmatched
    );
    s.authorizer = None;
    s.root_owner = Some("foreign".into());
    assert_eq!(
        apply_settlement(&mut list, &s, SCOPE),
        ApplyResult::Unmatched
    );
    s.root_owner = None;
    assert_eq!(apply_settlement(&mut list, &s, SCOPE), ApplyResult::Changed);
    s.success = false;
    assert_eq!(
        apply_settlement(&mut list, &s, SCOPE),
        ApplyResult::Conflict
    );
    assert_eq!(list[0].status, "settled");
}

#[test]
fn durable_save_failure_keeps_claim_and_replay_is_idempotent() {
    use crate::store::fault::{next, Fail};
    for failure in [Fail::NotWritten, Fail::NotDurable] {
        let dir = crate::store::test_dir::use_temp("pending-write");
        let hot = dir.0.join("h-0.json");
        let pending = dir.0.join("x402_pending.json");
        record_at(&hot, signed("N", "root", "root"), 10).unwrap();
        fs::write(dir.0.join("x402_settlements.json"),
            r#"[{"nonce":"N","tx":"TX","success":true},{"nonce":"n","tx":"tx","success":true},
                {"nonce":"n","tx":"other","success":false},{"nonce":"lost","tx":"TX","success":true}]"#).unwrap();
        let tick = || run_scan(&dir.0, &mut Retry::default(), vec![account(0, "root")]);
        next(failure);
        assert_eq!(tick(), 1);
        assert_eq!(claimed_files(&dir.0).len(), 1);
        assert_eq!(tick(), 0);
        assert!(claimed_files(&dir.0).is_empty());
        let leftover = PendingStore::load(&pending).unwrap().entries;
        assert_eq!(leftover.len(), 1);
        assert_eq!(leftover[0].nonce, "lost");
        assert_eq!(read_history_at(&hot)[0].settle_tx, "TX");
    }
}

#[test]
fn idle_retry_wakes_for_changes_switch_and_timeout() {
    let dir = crate::store::test_dir::use_temp("idle");
    let path = dir.0.join("x402_pending.json");
    let other = dir.0.join("x402_pending-8453.json");
    let archive = dir.0.join("history.archive.jsonl");
    let mut retry = Retry::default();
    retry.begin(&path, 100);
    retry.watch(archive.clone());
    assert!(retry.idle(&path, 159));
    assert!(!retry.idle(&path, 160));
    assert!(!retry.idle(&other, 101));
    fs::write(archive, "changed").unwrap();
    assert!(!retry.idle(&path, 101));
    retry.begin(&other, 102);
    assert!(!retry.idle(&path, 103));
    fs::write(dir.0.join("wallet.enc"), "changed").unwrap();
    assert!(!retry.idle(&other, 103));

    retry.block_load(&path, 104);
    fs::write(dir.0.join("wallet.enc"), "another wallet").unwrap();
    assert!(retry.idle(&path, 163));
    assert!(!retry.idle(&path, 164));
    fs::write(&path, "changed").unwrap();
    assert!(!retry.idle(&path, 105));
}

#[tokio::test]
async fn chain_switch_and_inbox_lock_preserve_both_batches() {
    use crate::chain::{with_pinned_chain, BASE_MAINNET, BASE_SEPOLIA};
    let dir = crate::store::test_dir::use_temp("pending-chains");
    let root = "0x1111111111111111111111111111111111111111";
    write_json(
        dir.0.join("wallet.enc"),
        &serde_json::json!({
            "version":3, "address":root, "salt":"", "nonce":"", "ciphertext":""
        }),
    )
    .unwrap();
    let inbox = dir.0.join("x402_settlements-8453.json");
    let pending = dir.0.join("x402_pending-8453.json");
    let sepolia = dir.0.join("x402_pending.json");
    let tick = |chain| with_pinned_chain(chain, async { apply_inbox() });
    let lock = fs::File::create(inbox.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    fs::write(&inbox, r#"[{"nonce":"N","tx":"main","success":true}]"#).unwrap();
    fs::write(
        dir.0.join("x402_settlements.json"),
        r#"[{"nonce":"N","tx":"test","success":true}]"#,
    )
    .unwrap();
    assert_eq!(tick(BASE_MAINNET.chain_id).await, 0);
    assert!(inbox.exists());
    drop(lock);
    assert_eq!(tick(BASE_MAINNET.chain_id).await, 0);
    assert!(!inbox.exists());
    assert_eq!(PendingStore::load(&pending).unwrap().entries[0].tx, "main");
    assert!(!sepolia.exists());
    assert_eq!(tick(BASE_SEPOLIA.chain_id).await, 0);
    assert_eq!(PendingStore::load(&sepolia).unwrap().entries[0].tx, "test");
    let hot = dir.0.join("history-8453.json");
    record_at(&hot, signed("N", root, root), 10).unwrap();
    assert_eq!(tick(BASE_MAINNET.chain_id).await, 1);
    assert_eq!(read_history_at(&hot)[0].settle_tx, "main");
    assert!(!pending.exists() && sepolia.exists());
}

#[test]
fn idle_skips_account_scan_but_claimed_replay_bypasses_it() {
    let dir = crate::store::test_dir::use_temp("idle-scan");
    let inbox = dir.0.join("x402_settlements.json");
    let pending = dir.0.join("x402_pending.json");
    let mut retry = Retry::default();
    let report = r#"[{"nonce":"N","tx":"tx","success":true}]"#;
    fs::write(&inbox, report).unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 0);
    assert_eq!(
        scan(
            &inbox,
            &pending,
            &mut retry,
            || panic!("계정 재조회"),
            |_| panic!("내역 재조회")
        ),
        0
    );
    let seen = now_secs() - 500;
    let claimed = dir
        .0
        .join(format!(".x402_settlements.json.claimed.{seen}.old"));
    fs::write(&claimed, report).unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 0);
    assert!(!claimed.exists());
    let entries = PendingStore::load(&pending).unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].first_seen, seen);
}

#[test]
fn corrupt_pending_is_quarantined_before_applying_new_reports() {
    let dir = crate::store::test_dir::use_temp("corrupt-pending");
    let pending = dir.0.join("x402_pending.json");
    let hot = dir.0.join("h-0.json");
    record_at(&hot, signed("N", "A", "A"), 10).unwrap();
    fs::write(&pending, b"{broken").unwrap();
    fs::write(
        dir.0.join("x402_settlements.json"),
        r#"[{"nonce":"N","tx":"TX","success":true},{"nonce":"other","tx":"Y","success":false}]"#,
    )
    .unwrap();
    assert_eq!(
        run_scan(&dir.0, &mut Retry::default(), vec![account(0, "A")]),
        1
    );
    let row = read_history_at(&hot).remove(0);
    assert_eq!(
        (row.status.as_str(), row.settle_tx.as_str()),
        ("settled", "TX")
    );
    assert!(!row.checked);
    assert!(claimed_files(&dir.0).is_empty());
    let saved = PendingStore::load(&pending).unwrap();
    assert_eq!(saved.entries.len(), 1);
    assert_eq!(saved.entries[0].nonce, "other");
    let broken = fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("x402_pending.broken.")
        })
        .unwrap();
    assert_eq!(fs::read(broken.path()).unwrap(), b"{broken");

    let main = dir.0.join("x402_pending-8453.json");
    for body in ["{one", "{two"] {
        fs::write(&main, body).unwrap();
        assert!(PendingStore::load_or_quarantine(&main, 123)
            .unwrap()
            .entries
            .is_empty());
    }
    let mut files: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("x402_pending-8453.broken.123.")
        })
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect();
    files.sort();
    assert_eq!(files, ["{one", "{two"]);
}

#[test]
fn incompatible_or_unreadable_store_preserves_inbox_and_throttles() {
    use super::pending::PendingLoadError;
    for io in [false, true] {
        let dir = crate::store::test_dir::use_temp("pending-unavailable");
        let pending = dir.0.join("x402_pending.json");
        let inbox = dir.0.join("x402_settlements.json");
        let future = r#"{"v":300,"entries":{"new":[]}}"#;
        let error = if io {
            fs::create_dir(&pending).unwrap();
            PendingLoadError::Io
        } else {
            fs::write(&pending, future).unwrap();
            PendingLoadError::UnsupportedVersion
        };
        assert_eq!(PendingStore::load(&pending).err(), Some(error));
        let report = r#"[{"nonce":"N","tx":"TX","success":true}]"#;
        fs::write(&inbox, report).unwrap();
        record_at(&dir.0.join("h-0.json"), signed("N", "A", "A"), 10).unwrap();
        let mut retry = Retry::default();
        for _ in 0..2 {
            assert_eq!(
                scan(&inbox, &pending, &mut retry, || panic!(), |_| panic!()),
                0
            );
            assert!(retry.blocked && retry.idle(&pending, now_secs()));
            assert!(claimed_files(&dir.0).is_empty());
            assert_eq!(fs::read_to_string(&inbox).unwrap(), report);
        }
        if io {
            fs::remove_dir(&pending).unwrap();
        } else {
            assert_eq!(fs::read_to_string(&pending).unwrap(), future);
            fs::remove_file(&pending).unwrap();
        }
        assert_eq!(run_scan(&dir.0, &mut retry, vec![account(0, "A")]), 1);
        assert!(claimed_files(&dir.0).is_empty());
    }
}

#[test]
fn unsupported_pending_version_leaves_new_batches_in_inbox_until_recovery() {
    let dir = crate::store::test_dir::use_temp("pending-future");
    let pending = dir.0.join("x402_pending.json");
    let inbox = dir.0.join("x402_settlements.json");
    let future = br#"{"v":99,"entries":[]}"#;
    fs::write(&pending, future).unwrap();
    let mut retry = Retry::default();
    let mut batch = Vec::new();
    for nonce in ["A", "B", "C"] {
        batch.push(serde_json::json!({"nonce":nonce, "tx":"TX", "success":true}));
        let raw = serde_json::to_vec(&batch).unwrap();
        fs::write(&inbox, &raw).unwrap();
        assert_eq!(
            scan(&inbox, &pending, &mut retry, || panic!(), |_| panic!()),
            0
        );
        assert!(retry.blocked && retry.idle(&pending, now_secs()));
        assert!(claimed_files(&dir.0).is_empty());
        assert_eq!(fs::read(&pending).unwrap(), future);
        assert_eq!(fs::read(&inbox).unwrap(), raw);
    }
    fs::write(&pending, br#"{"v":1,"entries":[]}"#).unwrap();
    assert!(!retry.idle(&pending, now_secs()));
    assert_eq!(run_scan(&dir.0, &mut retry, vec![]), 0);
    assert!(!inbox.exists() && claimed_files(&dir.0).is_empty());
    let saved = PendingStore::load(&pending).unwrap();
    assert_eq!(
        saved
            .entries
            .iter()
            .map(|s| s.nonce.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
}

#[test]
fn corrupt_inactive_history_cannot_bypass_pending_cap_or_idle_retry() {
    let dir = crate::store::test_dir::use_temp("pending-inactive");
    let pending = dir.0.join("x402_pending.json");
    let inbox = dir.0.join("x402_settlements.json");
    let inactive = dir.0.join("h-1.json");
    fs::write(&inactive, "{").unwrap();
    record_at(&dir.0.join("h-0.json"), signed("0000", "A", "A"), 10).unwrap();
    let mut retry = Retry::default();
    let accounts = || vec![account(0, "A"), account(1, "B")];
    for batch in 0..3 {
        let reports: Vec<_> = (0..400)
            .map(|i| Settlement {
                nonce: format!("{:04}", batch * 400 + i),
                tx: "TX".into(),
                success: true,
                ..Default::default()
            })
            .collect();
        write_json(inbox.clone(), &reports).unwrap();
        assert_eq!(
            run_scan(&dir.0, &mut retry, accounts()),
            u32::from(batch == 0)
        );
        assert!(claimed_files(&dir.0).is_empty());
        assert!(retry.idle(&pending, now_secs()));
        assert_eq!(
            scan(
                &inbox,
                &pending,
                &mut retry,
                || panic!("계정 재조회"),
                |_| panic!()
            ),
            0
        );
    }
    let saved = PendingStore::load(&pending).unwrap();
    assert_eq!(saved.entries.len(), PENDING_MAX_ENTRIES);
    assert_eq!(saved.entries[0].nonce, "0176");
    assert_eq!(fs::read_to_string(&inactive).unwrap(), "{");
    write_json(inactive, &[signed("1199", "B", "A")]).unwrap();
    assert_eq!(run_scan(&dir.0, &mut retry, accounts()), 1);
    assert_eq!(
        PendingStore::load(&pending).unwrap().entries.len(),
        PENDING_MAX_ENTRIES - 1
    );
    assert!(retry.idle(&pending, now_secs()));
}

mod ipc_guards {
    use super::*;
    use crate::history::corpus::{known_pay_tos, GuardScope};
    use crate::history::guard::{check_burst_and_amount, normalize_resource_url, RequestInfo};
    use crate::ipc::review::{request_digest, requests_match, verify_payment_review};
    use crate::ipc::risk::{
        assess, assess_with_policy_epoch, holds_autopay, payment_risks, Risk, UnverifiedField,
    };
    use crate::ipc::PaymentRequest;
    use crate::policy::{self, TaintEvidence, TaintReason};
    use crate::store::test_dir;
    use alloy::primitives::{hex, keccak256, U256};
    use serde_json::json;

    const ROOT: &str = "0x1111111111111111111111111111111111111111";
    const SECOND: &str = "0x2222222222222222222222222222222222222222";
    const TO: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OLD: &str = "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab";
    const ORIGIN: &str = "https://pay.example";
    const URL: &str = "HTTPS://PAY.EXAMPLE.:443/report///?secret=token#fragment";
    const NOW: u64 = 10_000;

    fn setup(name: &str) -> (test_dir::Guard, GuardScope, PaymentRequest) {
        let dir = test_dir::use_temp(name);
        write_json(
            dir.0.join("wallet.enc"),
            &json!({
                "version":3, "address":ROOT, "salt":"", "nonce":"", "ciphertext":""
            }),
        )
        .unwrap();
        let scope = GuardScope::active().unwrap();
        let req = serde_json::from_value(json!({
            "id":"abc123", "kind":"x402", "chain_id":scope.chain_id, "from":ROOT,
            "to":TO, "token":"USDC", "amount":"0.090000", "resource":URL,
            "memo":"test", "created":now_secs(), "result_protocol":2,
            "taint_checked":true, "tainted_from":""
        }))
        .unwrap();
        (dir, scope, req)
    }

    fn row(id: &str, ts: u64) -> HistoryEntry {
        let (origin, target_hash) = normalize_resource_url(URL).unwrap();
        HistoryEntry {
            id: id.into(),
            ts,
            origin,
            target_hash,
            from: ROOT.into(),
            spend_owner: Some(ROOT.into()),
            token: "USDC".into(),
            amount: "0.09".into(),
            status: "signed".into(),
            to: TO.into(),
            ..Default::default()
        }
    }

    #[test]
    fn target_keeps_path_case_and_port_but_discards_secrets() {
        let (origin, hash) = normalize_resource_url(URL).unwrap();
        assert_eq!(origin, ORIGIN);
        assert_eq!(
            hash,
            hex::encode(keccak256(b"kura-target-v1\0https://pay.example/report"))
        );
        for path in ["Report", "report%2F", "report/a"] {
            assert_ne!(
                normalize_resource_url(&format!("{ORIGIN}/{path}"))
                    .unwrap()
                    .1,
                hash
            );
        }
        assert_eq!(
            normalize_resource_url("http://[::1]:8080/").unwrap().0,
            "http://[::1]:8080"
        );
        assert_eq!(
            normalize_resource_url("http://LOCALHOST:80/").unwrap().0,
            "http://localhost"
        );
        for bad in [
            "",
            "file:///tmp",
            "ftp://pay.example",
            "https://@pay.example",
            "https://u:p@pay.example",
        ] {
            assert!(normalize_resource_url(bad).is_err());
        }
    }

    #[test]
    fn owner_status_and_disk_precedence() {
        let (_dir, scope, _) = setup("strict-history");
        let base = row("a", NOW);
        let mut rows = vec![base.clone(), base.clone()];
        for status in [
            "received", "failed", "blocked", "reverted", "expired", "canceled",
        ] {
            rows.push(HistoryEntry {
                status: status.into(),
                ..row(status, NOW)
            });
        }
        for (i, (from, root)) in [
            (SECOND, Some(ROOT)),
            (ROOT, Some(SECOND)),
            ("", None),
            ("", Some("")),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(HistoryEntry {
                from: from.into(),
                spend_owner: root.map(str::to_string),
                ..row(&i.to_string(), NOW)
            });
        }
        let memory = [base.clone(), row("b", NOW)];
        assert_eq!(
            corpus::merge(&scope, rows.clone(), &memory).unwrap().len(),
            2
        );
        let mut conflicting = HistoryEntry {
            status: "expired".into(),
            ..base
        };
        rows.push(conflicting.clone());
        assert!(corpus::merge(&scope, rows.clone(), &memory).is_err());
        conflicting.checked = true;
        *rows.last_mut().unwrap() = conflicting;
        let merged = corpus::merge(&scope, rows, &memory).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "b");
    }

    #[test]
    fn window_amounts_and_rapid_union() {
        let (_dir, scope, req) = setup("burst");
        let hot = history_path().unwrap();
        let target = normalize_resource_url(URL).unwrap();
        let info = RequestInfo {
            kind: "x402",
            token: "USDC",
            to: TO,
            amount: "0.090",
            target: Some(&target),
        };
        let mut rows = vec![
            row("599", NOW - 599),
            row("600", NOW - 600),
            row("601", NOW - 601),
            row("future", NOW + 1),
        ];
        rows.push(HistoryEntry {
            token: "ETH".into(),
            ..row("eth", NOW)
        });
        rows.push(HistoryEntry {
            from: SECOND.into(),
            ..row("wrong", NOW)
        });
        write_json(hot.clone(), &rows).unwrap();
        append_archive(&policy::history_archive_path(&hot), &rows[..2]).unwrap();
        let check = || check_burst_and_amount(&scope, &info, NOW).unwrap();
        assert_eq!(check().count, 2);
        assert_eq!(check().repeat, Some(599));
        assert_eq!(check().other_amount, None);
        rows.push(HistoryEntry {
            to: OLD.into(),
            amount: "0.08".into(),
            ..row("price", NOW - 60)
        });
        write_json(hot.clone(), &rows).unwrap();
        assert!(!assess(&req, &scope, NOW)
            .risks
            .iter()
            .any(|r| matches!(r, Risk::Rapid { .. })));
        rows.push(HistoryEntry {
            origin: String::new(),
            target_hash: String::new(),
            status: "sent".into(),
            amount: "0.07".into(),
            ..row("sent", NOW - 1)
        });
        write_json(hot.clone(), &rows).unwrap();
        assert_eq!(check().other_amount, Some((60, "0.08".into())));
        assert_eq!(check().count, 4);
        let report = assess(&req, &scope, NOW);
        assert!(report.risks.contains(&Risk::Rapid { count: 4, mins: 10 }));
        let transfer = RequestInfo {
            kind: "transfer",
            target: None,
            ..info
        };
        let burst = check_burst_and_amount(&scope, &transfer, NOW).unwrap();
        assert_eq!(burst.count, 3);
        assert_eq!(burst.other_amount, Some((1, "0.07".into())));
        assert_eq!(burst.repeat, Some(599));
        rows.push(HistoryEntry {
            amount: "bad".into(),
            ..row("bad", NOW)
        });
        write_json(hot, &rows).unwrap();
        assert!(assess(&req, &scope, NOW).risks.contains(&Risk::Unverified {
            what: UnverifiedField::History
        }));
    }

    #[test]
    fn full_archive_across_accounts_checks_membership_before_truncation() {
        let (dir, scope, mut req) = setup("pins");
        write_json(
            dir.0.join("wallet.enc"),
            &json!({
                "version":3, "address":ROOT, "salt":"", "nonce":"", "ciphertext":"",
                "accounts":[{"index":1, "address":SECOND}]
            }),
        )
        .unwrap();
        let hot = history_path_for(1).unwrap();
        let archive = policy::history_archive_path(&hot);
        let mut rows = Vec::new();
        for n in 1..=4 {
            rows.push(HistoryEntry {
                from: SECOND.into(),
                to: format!("0x{n:040x}"),
                ..row(&format!("id{n}"), 1)
            });
        }
        rows.push(HistoryEntry {
            from: SECOND.into(),
            status: "expired".into(),
            ..row("expired", 2)
        });
        rows.push(HistoryEntry {
            from: SECOND.into(),
            spend_owner: Some(TO.into()),
            ..row("other", 3)
        });
        rows.push(row("wrong-sender", 4));
        append_archive(&archive, &rows).unwrap();
        assert_eq!(known_pay_tos(&scope, ORIGIN).unwrap().len(), 4);
        assert!(known_pay_tos(&scope, "https://pay.example:8443")
            .unwrap()
            .is_empty());
        let report = assess(&req, &scope, NOW);
        assert!(report.risks.contains(&Risk::PayToChanged {
            host: "pay.example".into(),
            known: rows[..3].iter().map(|e| e.to.clone()).collect(),
            more: 1
        }));
        req.to = rows[3].to.clone();
        assert!(!assess(&req, &scope, NOW)
            .risks
            .iter()
            .any(|r| matches!(r, Risk::PayToChanged { .. })));
        fs::write(&archive, b"{broken\n").unwrap();
        assert!(known_pay_tos(&scope, ORIGIN).is_err());
        let report = assess(&req, &scope, NOW);
        assert!(report.risks.contains(&Risk::Unverified {
            what: UnverifiedField::History
        }));
        assert!(report.risks.contains(&Risk::Unverified {
            what: UnverifiedField::Corpus
        }));
    }

    #[test]
    fn missing_owner_quarantine_and_unreadable_history_hold_autopay() {
        let (dir, scope, req) = setup("guard-broken");
        let hot = history_path().unwrap();
        let aside = hot.with_extension(format!("broken.{}.json", NOW - 600));
        fs::write(aside, "bad").unwrap();
        assert!(corpus::window(&scope, NOW).is_err());
        assert!(corpus::window(&scope, NOW + 1).unwrap().is_empty());
        let report = assess(&req, &scope, NOW);
        assert_eq!(
            report
                .risks
                .iter()
                .filter(|r| matches!(
                    r,
                    Risk::Unverified {
                        what: UnverifiedField::History
                    }
                ))
                .count(),
            1
        );
        assert!(holds_autopay(&report));
        fs::remove_file(dir.0.join("wallet.enc")).unwrap();
        assert!(autopay_needs_human_for_repeat("USDC", TO, "1"));
        assert!(assess(&req, &scope, NOW).risks.contains(&Risk::Unverified {
            what: UnverifiedField::Owner
        }));
    }

    #[test]
    fn signed_history_stores_only_origin_and_hash() {
        let (_dir, scope, _) = setup("target-write");
        let sender = "0x4444444444444444444444444444444444444444";
        let (origin, hash) = normalize_resource_url(URL).unwrap();
        let reservation = Reservation {
            id: crate::history::new_record_id(),
            owner: scope.root_owner,
            chain_id: scope.chain_id,
            day: 1,
            is_usdc: true,
            amount: U256::from(90_000),
            auto: false,
        };
        let log = |o: &str, h: &str| {
            log_signed_with_target(
                sender,
                "USDC",
                TO,
                "0.09",
                "nonce",
                &reservation,
                Some((o, h)),
            )
        };
        assert!(log(URL, &hash).is_err());
        assert!(log(&origin, "bad").is_err());
        let id = log(&origin, &hash).unwrap();
        forget_recent(&id);
        let hot = history_path().unwrap();
        let body = fs::read_to_string(&hot).unwrap();
        assert!(!body.contains("report") && !body.contains("secret"));
        let rows = read_history_at(&hot);
        assert_eq!(rows[0].origin, origin);
        assert_eq!(rows[0].target_hash, hash);
        assert_eq!(rows[0].detail, "nonce");
    }

    #[test]
    fn immutable_fields_and_review_evidence() {
        let _serial = crate::finance::TEST_GATE.blocking_lock();
        let (_dir, scope, req) = setup("review-id");
        let mut lease = req.clone();
        lease.lease = true;
        assert!(requests_match(&req, &lease));
        let changes = json!({"id":"b","kind":"transfer","chain_id":1,"account":1,"from":SECOND,
            "token":"ETH","to":OLD,"amount":"0.090","memo":"new","resource":ORIGIN,
            "created":42,"result_protocol":1,"taint_checked":false,"tainted_from":null});
        for (key, value) in changes.as_object().unwrap() {
            let mut encoded = serde_json::to_value(&req).unwrap();
            encoded[key] = value.clone();
            let other = serde_json::from_value(encoded).unwrap();
            assert!(!requests_match(&req, &other), "{key}");
        }
        assert_eq!(request_digest(&req).len(), 64);
        let hot = history_path().unwrap();
        let pay = HistoryEntry {
            to: OLD.into(),
            amount: "0.08".into(),
            ..row("changed", NOW - 60)
        };
        let save = |id| write_json(hot.clone(), &[pay.clone(), row(id, NOW - 20)]).unwrap();
        save("a");
        let first = assess(&req, &scope, NOW);
        assert!(first.risks.contains(&Risk::Repeat { secs: 20 }));
        assert!(first.risks.contains(&Risk::AmountChanged {
            secs: 60,
            amount: "0.08".into()
        }));
        assert!(first
            .risks
            .iter()
            .any(|r| matches!(r, Risk::SimilarAddress { .. })));
        assert_eq!(first.review_id, assess(&req, &scope, NOW + 5).review_id);
        assert_ne!(
            first.review_id,
            assess_with_policy_epoch(&req, &scope, NOW, 1).review_id
        );
        assert!(verify_payment_review(&first, Some(&first.review_id), None).is_err());
        assert!(verify_payment_review(&first, Some(&first.review_id), Some(true)).is_ok());
        save("b");
        let next = assess(&req, &scope, NOW);
        assert_eq!(first.risks, next.risks);
        assert_ne!(first.review_id, next.review_id);
        assert_eq!(
            verify_payment_review(&next, Some(&first.review_id), Some(true)).unwrap_err(),
            "REVIEW_CHANGED"
        );
    }

    #[test]
    fn live_command_rejects_expiry_replacement_and_wrong_scope() {
        let _serial = crate::finance::TEST_GATE.blocking_lock();
        let (dir, scope, mut req) = setup("payment-risks");
        let path = dir.0.join("payment_request.json");
        let run = |r: &PaymentRequest| {
            write_json(path.clone(), r).unwrap();
            payment_risks("abc123".into())
        };
        let report = run(&req).unwrap();
        assert!(!holds_autopay(&report));
        assert_eq!(report.request_digest, request_digest(&req));
        let raced = crate::ipc::risk::payment_risks_with(&req.id, |original, scope, now| {
            let mut swapped = original.clone();
            swapped.amount = "1".into();
            write_json(path.clone(), &swapped).unwrap();
            assess(original, scope, now)
        });
        assert_eq!(raced.unwrap_err(), "REVIEW_CHANGED");
        req.amount = "1".into();
        assert_ne!(run(&req).unwrap().review_id, report.review_id);
        req.account = 1;
        assert!(run(&req).is_err());
        req.account = 0;
        req.from = SECOND.into();
        assert!(run(&req).is_err());
        req.from = ROOT.into();
        req.chain_id = 1;
        assert!(run(&req).is_err());
        req.chain_id = scope.chain_id;
        req.created = now_secs() - 300;
        assert!(run(&req).is_err());
        req.created = now_secs();
        req.id = "changed".into();
        assert!(run(&req).is_err());
    }

    #[test]
    fn request_evidence_and_shared_stores_are_additive_and_expire() {
        let (dir, scope, mut req) = setup("taint-live");
        let key = hex::encode(keccak256(ROOT));
        let put = |key: &str, data| {
            let (path, lock) = policy::taint_store_paths(&dir.0, key).unwrap();
            write_json(path.clone(), &data).unwrap();
            fs::write(&lock, []).unwrap();
            (path, lock)
        };
        let (file, lock) = put(
            &key,
            json!({"v":1,"entries":[
                {"source_origin":"https://source.example","at_secs":NOW-900,"addresses":[TO.to_uppercase()]},
                {"source_origin":ORIGIN,"at_secs":NOW,"addresses":[TO],"partial":true},
                {"source_origin":"https://expired.example","at_secs":NOW-901,"partial":true}
            ]}),
        );
        put(
            policy::TAINT_UNATTRIBUTED_KEY,
            json!({"v":1,"entries":[
            {"source_origin":"https://ref.example","at_secs":NOW,"from_redirect":true,"cross_origins":[ORIGIN]}
        ],"store_degraded_at":NOW-900}),
        );
        req.taint = TaintEvidence::tainted("partial:https://other.example");
        let risks = assess(&req, &scope, NOW).risks;
        let tainted = |source: &str, reason| Risk::Tainted {
            source: source.into(),
            reason,
        };
        assert_eq!(risks.len(), 4, "{risks:?}");
        assert!(risks.contains(&tainted("https://ref.example", TaintReason::Redirect)));
        assert!(risks.contains(&tainted("https://source.example", TaintReason::Body)));
        assert!(risks.contains(&tainted("https://other.example", TaintReason::Partial)));
        assert!(risks.contains(&tainted("", TaintReason::Store)));
        assert_eq!(assess(&req, &scope, NOW + 1).risks.len(), 2);
        req.kind = "transfer".into();
        req.resource.clear();
        req.taint = TaintEvidence::clean();
        let transfer = assess(&req, &scope, NOW + 1);
        assert_eq!(transfer.risks, [tainted(ORIGIN, TaintReason::Body)]);
        let unverified = Risk::Unverified {
            what: UnverifiedField::Taint,
        };
        let guard = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock)
            .unwrap();
        guard.try_lock().unwrap();
        assert!(assess(&req, &scope, NOW).risks.contains(&unverified));
        drop(guard);
        fs::write(&file, "{").unwrap();
        assert!(assess(&req, &scope, NOW).risks.contains(&unverified));
        fs::remove_file(file).unwrap();
        assert!(assess(&req, &scope, NOW).risks.contains(&unverified));
    }

    #[test]
    fn missing_or_invalid_evidence_is_never_clear() {
        let (_dir, scope, mut req) = setup("taint-missing");
        req.resource = "not a URL".into();
        for taint in [
            TaintEvidence::default(),
            TaintEvidence {
                taint_checked: true,
                tainted_from: None,
            },
            TaintEvidence {
                taint_checked: false,
                tainted_from: Some(String::new()),
            },
            TaintEvidence::tainted("https://example.com/secret"),
            TaintEvidence::tainted("https://bad:port"),
        ] {
            req.taint = taint;
            let report = assess(&req, &scope, NOW);
            assert!(holds_autopay(&report));
            assert_eq!(
                report.risks,
                [
                    Risk::Unverified {
                        what: UnverifiedField::Resource
                    },
                    Risk::Unverified {
                        what: UnverifiedField::Taint
                    }
                ]
            );
        }
    }
}
