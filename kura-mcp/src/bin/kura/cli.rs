// Kura CLI 도움말 문자열과 명령줄 인자·옵션 파서.
// 미정의 옵션과 값 누락을 즉시 거부하고 `--agent` 숫자 옵션을 검증한다.

use std::collections::{HashMap, HashSet};

use kura_mcp::{tf, ts};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP_KO: &str = "\
Kura — AI 에이전트 전용 로컬 지갑 CLI

사용법:
  kura status                  지갑 상태와 주소
  kura balance                 USDC(결제) · ETH(가스) 잔액
  kura history [--limit N]     최근 거래 내역 (기본 20)
  kura services [--category <종류>] [--all] [--json]
                               검증된 x402 예시 서비스 목록 (오프라인)
  kura pay <주소> <금액> [옵션]    결제(송금) 요청 → 지갑 앱에서 비밀번호로 승인
       --token USDC|ETH        토큰 (기본 USDC)
       --memo \"사유\"            승인 창에 보일 결제 사유
       --agent N               받는 쪽 ERC-8004 번호 (등록 지갑과 대조)
       --project 이름           결제를 묶을 프로젝트 이름
  kura fetch <URL> [옵션]       x402 유료 리소스 결제 후 가져오기
       --method POST           HTTP method (기본 GET — GET·POST·PUT·PATCH·DELETE)
       --data '{\"q\":\"…\"}'      보낼 JSON 객체 (결제 재요청에도 같은 값을 보냅니다)
       --memo \"사유\"            승인 창에 보일 결제 사유
       --agent N               판매자 ERC-8004 번호 (등록 지갑·도메인과 대조)
       --project 이름           여러 결제를 한 작업으로 묶는 프로젝트 이름
       --fresh                 저장된 응답이 있어도 새로 구매
  kura worker daemon [--once]  지갑 앱에서 만든 자동화 규칙을 주기마다 실행 (무인 자율 승인만)
  kura worker run <규칙ID>      규칙 1회 실행 (--headless 면 승인 창 없이 자율 승인만)
  kura worker list             자동화 규칙 목록
  kura worker runs [--rule <규칙ID>] [--limit N]
                               최근 실행 기록

전역 옵션:
  --json        기계가 읽는 JSON 으로 출력 (스크립트용)
  -h, --help    이 도움말
  -V, --version 버전

보안: 비밀번호는 절대 CLI 로 받지 않습니다. 결제는 기본적으로 지갑 앱의 승인 창에서 사람이
승인해야 실행되고(최대 5분 대기, 앱에서 자율 결제를 켠 경우에만 그 한도 안에서 자동 승인),
건당·하루 한도, 긴급 잠금, 신뢰 주소는 앱이 강제합니다.";

const HELP_EN: &str = "\
Kura — a local wallet CLI for AI agents

Usage:
  kura status                     wallet state and address
  kura balance                    USDC (payments) and ETH (gas) balances
  kura history [--limit N]        recent transactions (default 20)
  kura services [--category <kind>] [--all] [--json]
                                  verified x402 example services (offline)
  kura pay <address> <amount>     ask to pay → approve with your password in the app
       --token USDC|ETH           token (USDC by default)
       --memo \"reason\"            what the payment is for, shown in the approval window
       --agent N                  recipient's ERC-8004 number (compared with the registered wallet)
       --project name             project name to group this payment under
  kura fetch <URL> [options]      pay for an x402 resource and fetch it
       --method POST              HTTP method (GET by default — GET, POST, PUT, PATCH, DELETE)
       --data '{\"q\":\"…\"}'         JSON object to send (the paid retry sends the same)
       --memo \"reason\"            what the payment is for, shown in the approval window
       --agent N                  seller's ERC-8004 number (compared with the registered wallet/domain)
       --project name             project name that groups several payments into one task
       --fresh                    buy again even if a saved response is still fresh
  kura worker daemon [--once]     run the automation rules made in the wallet app on schedule (unattended autopay only)
  kura worker run <rule-id>       run one rule once (--headless: autopay only, no approval window)
  kura worker list                automation rules
  kura worker runs [--rule <rule-id>] [--limit N]
                                  recent runs

Global options:
  --json        machine-readable JSON output (for scripts)
  -h, --help    this help
  -V, --version version

Security: this CLI never takes your password. By default a payment only goes out after you
approve it in the wallet app (it waits up to 5 minutes; automatic approval happens only within
the limit you set if you turned autopay on), and the app enforces the per-payment and daily
limits, the emergency lock, and trusted addresses.";

/// 현재 언어에 맞는 도움말 문자열을 반환한다.
pub(crate) fn help() -> &'static str {
    ts!(HELP_KO, HELP_EN)
}

/// 파싱된 CLI 인자.
pub(crate) struct Cli {
    pub(crate) json: bool,
    pub(crate) positionals: Vec<String>,
    pub(crate) opts: HashMap<String, String>,
    /// 값 없이 켜는 옵션(`--fresh`·`--all`).
    pub(crate) flags: HashSet<String>,
}

/// 값을 받는 옵션 목록(`--key value` 또는 `--key=value`).
const VALUE_OPTS: [&str; 9] = [
    "token", "memo", "limit", "agent", "method", "data", "project", "category", "rule",
];
/// 값 없이 켜는 옵션 목록.
const FLAG_OPTS: [&str; 4] = ["fresh", "all", "headless", "once"];

pub(crate) enum Parsed {
    Run(Cli),
    Help,
    Version,
    Error(String),
}

/// 명령줄 인자를 파싱한다(`-h`/`--help`·`-V`/`--version` 즉시 처리, 미정의 옵션 거부).
pub(crate) fn parse(args: &[String]) -> Parsed {
    let mut cli = Cli {
        json: false,
        positionals: Vec::new(),
        opts: HashMap::new(),
        flags: HashSet::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-h" | "--help" => return Parsed::Help,
            "-V" | "--version" => return Parsed::Version,
            "--json" => cli.json = true,
            _ if a.starts_with("--") => {
                let body = &a[2..];
                if FLAG_OPTS.contains(&body) {
                    cli.flags.insert(body.to_string());
                } else if let Some((k, v)) = body.split_once('=') {
                    if !VALUE_OPTS.contains(&k) {
                        return Parsed::Error(tf!(
                            "알 수 없는 옵션입니다: --{k}",
                            "Unknown option: --{k}"
                        ));
                    }
                    cli.opts.insert(k.to_string(), v.to_string());
                } else if VALUE_OPTS.contains(&body) {
                    // `--`로 시작하는 다음 토큰은 값 누락으로 거부한다(`--key=값` 형식 사용).
                    match args.get(i + 1) {
                        Some(v) if !v.starts_with("--") => {
                            cli.opts.insert(body.to_string(), v.clone());
                            i += 1;
                        }
                        _ => {
                            return Parsed::Error(tf!(
                                "--{body} 에 값이 필요합니다 (값이 --로 시작하면 --{body}=값 형태로 주십시오)",
                                "--{body} needs a value (if the value starts with --, write it as --{body}=value)"
                            ))
                        }
                    }
                } else {
                    return Parsed::Error(tf!("알 수 없는 옵션입니다: {a}", "Unknown option: {a}"));
                }
            }
            _ => cli.positionals.push(a.clone()),
        }
        i += 1;
    }
    Parsed::Run(cli)
}

/// `--agent` 옵션을 정수로 파싱한다(오타가 미조회로 묻히지 않도록 즉시 오류 반환).
pub(crate) fn agent_opt(cli: &Cli) -> Result<Option<u64>, String> {
    match cli.opts.get("agent") {
        Some(v) => Ok(Some(v.trim().parse::<u64>().map_err(|_| {
            tf!(
                "--agent 는 숫자여야 합니다: {v:?}",
                "--agent must be a number: {v:?}"
            )
        })?)),
        None => Ok(None),
    }
}
