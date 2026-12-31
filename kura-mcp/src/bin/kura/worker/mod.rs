// `kura worker` — 격리 자동화 워커 규칙 조회·수동 실행·상주 데몬.
// 규칙은 지갑 앱이 쓰고 이 명령은 읽기만 한다. 결제는 `kura-worker` 키로 서명한 요청만 보낸다.

use kura_mcp::chain::active_chain;
use kura_mcp::i18n::{lang, Lang};
use kura_mcp::payment::now_secs;
use kura_mcp::policy::worker::{
    read_worker_rules_in, read_worker_runs_in, WorkerRule, WorkerRunRecord, WorkerRunStatus,
    WorkerRunTrigger, WorkerTarget, WorkerTrigger,
};
use kura_mcp::{tf, ts};

use crate::cli::Cli;
use crate::format::{print_json, rel_time};

mod daemon;

const USAGE_KO: &str = "kura worker daemon [--once] | run <규칙ID> [--headless] [--fresh] | list | runs [--rule <규칙ID>] [--limit N]";
const USAGE_EN: &str = "kura worker daemon [--once] | run <rule-id> [--headless] [--fresh] | list | runs [--rule <rule-id>] [--limit N]";

pub(crate) async fn cmd_worker(cli: &Cli, rest: &[String]) -> Result<bool, String> {
    let sub = rest.first().map(String::as_str).unwrap_or("");
    match sub {
        "daemon" => daemon::run(cli.flags.contains("once"), cli.json).await,
        "run" => cmd_run(cli, rest.get(1).map(String::as_str)).await,
        "list" => cmd_list(cli).map(|()| true),
        "runs" => cmd_runs(cli).map(|()| true),
        _ => Err(tf!(
            "사용법: {}",
            "Usage: {}",
            ts!(USAGE_KO, USAGE_EN)
        )),
    }
}

/// 수동 실행. `--headless`가 없으면 지갑 앱 승인 창을 거친다.
async fn cmd_run(cli: &Cli, id: Option<&str>) -> Result<bool, String> {
    let id = id.ok_or_else(|| tf!("사용법: {}", "Usage: {}", ts!(USAGE_KO, USAGE_EN)))?;
    let dir = kura_mcp::wallet::data_dir()?;
    let rules = read_worker_rules_in(&dir)?;
    let rule = rules
        .rules
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| tf!("규칙을 찾지 못했습니다: {id}", "Rule not found: {id}"))?;
    let record = kura_mcp::worker::execute_rule_in(
        &dir,
        rule,
        WorkerRunTrigger::Manual,
        cli.flags.contains("headless"),
        cli.flags.contains("fresh"),
        active_chain().chain_id,
    )
    .await;
    print_record(cli.json, &record)?;
    Ok(record.status == WorkerRunStatus::Ok)
}

fn cmd_list(cli: &Cli) -> Result<(), String> {
    let dir = kura_mcp::wallet::data_dir()?;
    let file = read_worker_rules_in(&dir)?;
    if cli.json {
        return print_json(&file);
    }
    let l = lang();
    if file.rules.is_empty() {
        println!("{}", ts!("등록된 규칙이 없습니다.", "No rules yet."));
        return Ok(());
    }
    if file.paused {
        println!("{}", ts!("전체 일시정지 중", "All rules paused"));
    }
    for r in &file.rules {
        println!("{}", rule_line(r, l));
    }
    Ok(())
}

fn cmd_runs(cli: &Cli) -> Result<(), String> {
    let limit = match cli.opts.get("limit") {
        Some(v) => v.trim().parse::<usize>().map_err(|_| {
            tf!("--limit 는 숫자여야 합니다: {v:?}", "--limit must be a number: {v:?}")
        })?,
        None => 20,
    };
    let dir = kura_mcp::wallet::data_dir()?;
    let runs: Vec<WorkerRunRecord> = read_worker_runs_in(&dir)?
        .runs
        .into_iter()
        .filter(|r| cli.opts.get("rule").is_none_or(|id| &r.rule_id == id))
        .take(limit)
        .collect();
    if cli.json {
        return print_json(&runs);
    }
    if runs.is_empty() {
        println!("{}", ts!("실행 기록이 없습니다.", "No runs yet."));
    }
    let (now, l) = (now_secs(), lang());
    for r in &runs {
        println!("{}", run_line(r, now, l));
    }
    Ok(())
}

fn print_record(json: bool, r: &WorkerRunRecord) -> Result<(), String> {
    if json {
        return print_json(r);
    }
    println!("{}", run_line(r, now_secs(), lang()));
    if !r.detail.is_empty() {
        eprintln!("{}", r.detail);
    }
    Ok(())
}

fn rule_line(r: &WorkerRule, l: Lang) -> String {
    let every = match r.trigger {
        WorkerTrigger::Interval { every_secs } => match l {
            Lang::Ko => format!("{}분마다", every_secs / 60),
            Lang::En => format!("every {} min", every_secs / 60),
        },
        WorkerTrigger::Manual => match l {
            Lang::Ko => "수동".into(),
            Lang::En => "manual".into(),
        },
    };
    let target = match &r.target {
        WorkerTarget::Url { url, .. } => url.as_str(),
        WorkerTarget::Service { service_id, .. } => service_id.as_str(),
    };
    let mark = if r.enabled { "●" } else { "○" };
    format!(
        "{mark} {}  {}  · {every} · ≤ {} USDC · {target}",
        r.id, r.name, r.max_price_usdc
    )
}

pub(crate) fn status_label(s: WorkerRunStatus, l: Lang) -> &'static str {
    use WorkerRunStatus::*;
    match (s, l) {
        (Ok, Lang::Ko) => "✓ 완료",
        (Ok, Lang::En) => "✓ ok",
        (SkippedPrice, Lang::Ko) => "– 가격 초과",
        (SkippedPrice, Lang::En) => "– over price",
        (PausedLocked, Lang::Ko) => "⏸ 보류",
        (PausedLocked, Lang::En) => "⏸ held",
        (Blocked, Lang::Ko) => "✗ 차단",
        (Blocked, Lang::En) => "✗ blocked",
        (Uncertain, Lang::Ko) => "△ 불명",
        (Uncertain, Lang::En) => "△ uncertain",
        (Error, Lang::Ko) => "✗ 오류",
        (Error, Lang::En) => "✗ error",
    }
}

pub(crate) fn run_line(r: &WorkerRunRecord, now: u64, l: Lang) -> String {
    let changed = match (r.changed, l) {
        (true, Lang::Ko) => " · 변경됨",
        (true, Lang::En) => " · changed",
        _ => "",
    };
    format!(
        "{}  {}  {}  {}{changed}",
        rel_time(now, r.finished_at, l),
        status_label(r.status, l),
        r.rule_id,
        r.summary
    )
}
