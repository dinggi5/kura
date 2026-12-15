// Kura CLI 어댑터. MCP 서버와 `kura_mcp` 코어 모듈을 공유한다.
// 비밀번호는 인자로 받지 않으며, 결제 명령은 GUI 파일 IPC 승인을 거쳐 실행한다.

use std::collections::HashMap;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use kura_mcp::chain::active_chain;
use kura_mcp::erc8004::AgentTrust;
use kura_mcp::fetch::FetchRequest;
use kura_mcp::flow::{self, X402Outcome};
use kura_mcp::i18n::{lang, Lang};
use kura_mcp::wallet;
use kura_mcp::{tf, ts};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP_KO: &str = "\
Kura — AI 에이전트 전용 로컬 지갑 CLI

사용법:
  kura status                  지갑 상태와 주소
  kura balance                 USDC(결제) · ETH(가스) 잔액
  kura history [--limit N]     최근 거래 내역 (기본 20)
  kura pay <주소> <금액> [옵션]    결제(송금) 요청 → 지갑 앱에서 비번 승인
       --token USDC|ETH        토큰 (기본 USDC)
       --memo \"사유\"            승인 팝업에 보일 결제 사유
       --agent N               받는 쪽 ERC-8004 번호 (등록 지갑과 대조)
  kura fetch <URL> [옵션]       x402 유료 리소스를 결제하고 가져온다
       --method POST           HTTP method (기본 GET — GET·POST·PUT·PATCH·DELETE)
       --data '{\"q\":\"…\"}'      보낼 JSON 객체 (결제 재요청에도 같은 값이 실려요)
       --memo \"사유\"            승인 팝업에 보일 결제 사유
       --agent N               판매자 ERC-8004 번호 (등록 지갑·도메인과 대조)

전역 옵션:
  --json        기계가 읽는 JSON 으로 출력 (스크립트용)
  -h, --help    이 도움말
  -V, --version 버전

보안: 비밀번호는 절대 CLI 로 받지 않습니다. 결제는 기본값으로 지갑 앱이 팝업으로 사람 승인을
받아야 실행되고(최대 5분 대기; 앱에서 자율 결제를 켠 경우만 그 한도 안에서 자동 승인),
단일/일일 한도·긴급잠금·신뢰 주소는 앱이 강제합니다.";

const HELP_EN: &str = "\
Kura — a local wallet CLI for AI agents

Usage:
  kura status                     wallet state and address
  kura balance                    USDC (payments) and ETH (gas) balances
  kura history [--limit N]        recent transactions (default 20)
  kura pay <address> <amount>     ask to pay → approve with your password in the app
       --token USDC|ETH           token (USDC by default)
       --memo \"reason\"            what the payment is for, shown in the approval window
       --agent N                  recipient's ERC-8004 number (compared with the registered wallet)
  kura fetch <URL> [options]      pay for an x402 resource and fetch it
       --method POST              HTTP method (GET by default — GET, POST, PUT, PATCH, DELETE)
       --data '{\"q\":\"…\"}'         JSON object to send (the paid retry sends the same)
       --memo \"reason\"            what the payment is for, shown in the approval window
       --agent N                  seller's ERC-8004 number (compared with the registered wallet/domain)

Global options:
  --json        machine-readable JSON output (for scripts)
  -h, --help    this help
  -V, --version version

Security: this CLI never takes your password. By default a payment only goes out after you
approve it in the wallet app (it waits up to 5 minutes; automatic approval happens only within
the limit you set if you turned autopay on), and the app enforces the per-payment and daily
limits, the emergency lock, and trusted addresses.";

/// 현재 언어에 맞는 도움말 문자열을 반환한다.
fn help() -> &'static str {
    ts!(HELP_KO, HELP_EN)
}

/// 파싱된 CLI 인자.
struct Cli {
    json: bool,
    positionals: Vec<String>,
    opts: HashMap<String, String>,
}

/// 값을 받는 옵션 목록(`--key value` 또는 `--key=value`).
const VALUE_OPTS: [&str; 6] = ["token", "memo", "limit", "agent", "method", "data"];

enum Parsed {
    Run(Cli),
    Help,
    Version,
    Error(String),
}

/// 명령줄 인자를 파싱한다(`-h`/`--help`·`-V`/`--version` 즉시 처리, 미정의 옵션 거부).
fn parse(args: &[String]) -> Parsed {
    let mut cli = Cli {
        json: false,
        positionals: Vec::new(),
        opts: HashMap::new(),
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
                if let Some((k, v)) = body.split_once('=') {
                    if !VALUE_OPTS.contains(&k) {
                        return Parsed::Error(tf!(
                            "알 수 없는 옵션: --{k}",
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
                                "--{body} 에 값이 필요해요 (값이 --로 시작하면 --{body}=값 형태로 주세요)",
                                "--{body} needs a value (if the value starts with --, write it as --{body}=value)"
                            ))
                        }
                    }
                } else {
                    return Parsed::Error(tf!("알 수 없는 옵션: {a}", "Unknown option: {a}"));
                }
            }
            _ => cli.positionals.push(a.clone()),
        }
        i += 1;
    }
    Parsed::Run(cli)
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse(&args) {
        Parsed::Help => {
            println!("{}", help());
            return ExitCode::SUCCESS;
        }
        Parsed::Version => {
            println!("kura {VERSION}");
            return ExitCode::SUCCESS;
        }
        Parsed::Error(msg) => {
            eprintln!("{msg}\n\n{}", help());
            return ExitCode::FAILURE;
        }
        Parsed::Run(cli) => cli,
    };

    let cmd = cli.positionals.first().map(String::as_str).unwrap_or("");
    if cmd.is_empty() {
        println!("{}", help());
        return ExitCode::SUCCESS;
    }
    // 잘못된 `KURA_CHAIN_ID`를 출력 전에 즉시 검증한다(`active_chain`은 지연 호출).
    let _ = active_chain();
    if kura_mcp::chain::fell_back_from_legacy_arc() {
        eprintln!(
            "{}",
            ts!(
                "안내: Arc 네트워크 지원이 종료되어 안전을 위해 Base Sepolia(테스트넷)로 동작 중입니다. 지갑 앱 설정에서 Base 네트워크를 선택해 저장하세요.",
                "Notice: Arc network support has ended, so Kura is safely running on Base Sepolia (testnet). Pick a Base network in the wallet app Settings and save."
            )
        );
    }
    let rest = &cli.positionals[cli.positionals.len().min(1)..];

    // 파이프 출력 시 stdout 버퍼 flush를 보장하기 위해 `process::exit` 대신 `ExitCode`를 반환한다.
    let result: Result<bool, String> = match cmd {
        "status" => cmd_status(&cli).await.map(|_| true),
        "balance" | "balances" => cmd_balance(&cli).await.map(|_| true),
        "history" => cmd_history(&cli).await.map(|_| true),
        "pay" => cmd_pay(&cli, rest).await,
        "fetch" => cmd_fetch(&cli, rest).await,
        other => {
            let help = help();
            Err(tf!(
                "알 수 없는 명령: {other}\n\n{help}",
                "Unknown command: {other}\n\n{help}"
            ))
        }
    };

    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE, // 결제 거부·실패
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}

// --- 읽기 명령 ---

async fn cmd_status(cli: &Cli) -> Result<(), String> {
    let s = wallet::wallet_status()?;
    if cli.json {
        print_json(&s)?;
        return Ok(());
    }
    let state = match s.state.as_str() {
        "encrypted" => ts!("암호화됨 ✓", "encrypted ✓"),
        "legacy" => ts!(
            "평문 (앱에서 비번 설정 필요)",
            "unencrypted (set a password in the app)"
        ),
        _ => ts!(
            "없음 (앱에서 지갑을 먼저 만드세요)",
            "none (create a wallet in the app first)"
        ),
    };
    println!("{}", tf!("지갑      {state}", "Wallet    {state}"));
    if let Some(addr) = &s.address {
        println!("{}", tf!("주소      {addr}", "Address   {addr}"));
        // 계정이 둘 이상일 때만 활성 계정 정보를 표시한다.
        if s.accounts.len() > 1 {
            let label = s
                .accounts
                .iter()
                .find(|a| a.index == s.account)
                .map(|a| a.label.clone())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| tf!("계정 {}", "Account {}", s.account + 1));
            println!(
                "{}",
                tf!(
                    "계정      {label} ({}개 중 활성)",
                    "Account   {label} (active of {})",
                    s.accounts.len()
                )
            );
        }
        println!(
            "{}",
            tf!(
                "백업      {}",
                "Backup    {}",
                if s.backed_up {
                    ts!("완료", "done")
                } else {
                    ts!("안 됨 — 시드 백업 권장", "not yet — back up your 12 words")
                }
            )
        );
    }
    println!(
        "{}",
        tf!(
            "네트워크  {}",
            "Network   {}",
            network_label_for(s.chain_id)
        )
    );
    Ok(())
}

async fn cmd_balance(cli: &Cli) -> Result<(), String> {
    let s = wallet::wallet_status()?;
    let addr = s.address.ok_or_else(|| {
        ts!(
            "지갑이 아직 없어요. 앱에서 먼저 만드세요.",
            "There's no wallet yet. Create one in the app first."
        )
        .to_string()
    })?;
    let chain = active_chain();
    let b = wallet::get_balances_on(&addr, chain).await?;
    if cli.json {
        print_json(&b)?;
        return Ok(());
    }
    println!(
        "{}",
        tf!(
            "USDC  {}  (결제용)",
            "USDC  {}  (for payments)",
            trim_zeros(&b.usdc)
        )
    );
    println!(
        "{}",
        tf!("ETH   {}  (가스용)", "ETH   {}  (for gas)", trim_zeros(&b.eth))
    );
    println!(
        "{}",
        tf!(
            "네트워크  {}",
            "Network   {}",
            network_label_for(chain.chain_id)
        )
    );
    Ok(())
}

async fn cmd_history(cli: &Cli) -> Result<(), String> {
    // 보관 파일까지 조회하므로 상한을 두지 않는다.
    let limit = match cli.opts.get("limit") {
        Some(v) => v.parse::<usize>().map_err(|_| {
            tf!(
                "--limit 은 0 이상의 정수여야 해요: {v}",
                "--limit must be a whole number, 0 or more: {v}"
            )
        })?,
        None => 20,
    };
    let list = wallet::read_history(limit);
    if cli.json {
        print_json(&list)?;
        return Ok(());
    }
    if list.is_empty() {
        println!(
            "{}",
            ts!("아직 거래 내역이 없어요.", "No transactions yet.")
        );
        return Ok(());
    }
    let now = now_secs();
    for e in &list {
        // 정산된 x402는 `settle_tx`, 그 외는 `detail`을 트랜잭션 증빙으로 표시한다.
        let hash = if !e.settle_tx.is_empty() {
            &e.settle_tx
        } else {
            &e.detail
        };
        // 입금(`received`)은 보낸 주소를 역방향 화살표로 표시한다.
        let counterpart = if e.status == "received" {
            if e.to.is_empty() {
                format!("← {}", ts!("컨트랙트", "a contract"))
            } else {
                format!("← {}", shorten(&e.to))
            }
        } else {
            format!("→ {}", shorten(&e.to))
        };
        let mut line = format!(
            "{}  ·  {} {}  ·  {}  ·  {}",
            status_label(&e.status, lang()),
            e.token,
            e.amount,
            rel_time(now, e.ts, lang()),
            counterpart,
        );
        if hash.starts_with("0x") {
            line.push_str(&format!("  ·  tx {}", shorten(hash)));
        }
        println!("{line}");
    }
    Ok(())
}

// --- 결제 명령 ---

/// 송금을 요청하고 승인(`approved`) 여부를 반환한다.
async fn cmd_pay(cli: &Cli, rest: &[String]) -> Result<bool, String> {
    let to = rest.first().ok_or_else(|| {
        ts!(
            "받는 주소가 필요해요.\n\nkura pay <주소> <금액> [--token USDC|ETH] [--memo \"사유\"]",
            "A recipient address is required.\n\nkura pay <address> <amount> [--token USDC|ETH] [--memo \"reason\"]"
        )
        .to_string()
    })?;
    let amount = rest.get(1).ok_or_else(|| {
        ts!(
            "금액이 필요해요.\n\nkura pay <주소> <금액> [--token USDC|ETH] [--memo \"사유\"]",
            "An amount is required.\n\nkura pay <address> <amount> [--token USDC|ETH] [--memo \"reason\"]"
        )
        .to_string()
    })?;
    let token = cli.opts.get("token").map(String::as_str).unwrap_or("USDC");
    let memo = cli.opts.get("memo").map(String::as_str).unwrap_or("");
    let agent_id = agent_opt(cli)?;

    // 요청 파일이 실제로 작성된 뒤 대기 안내를 출력한다.
    let quiet = cli.json;
    let out = flow::run_payment(token, to, amount, memo, agent_id, || {
        if !quiet {
            // 요청 파일 생성 후 호출되므로 파이프 종료 시 패닉으로 취소 가드를 건너뛰어
            // 고아 요청이 남지 않도록 `println!` 대신 오류를 무시하는 `writeln!`을 사용한다.
            use std::io::Write;
            let _ = writeln!(
                std::io::stdout(),
                "{}",
                ts!(
                    "지갑 앱 승인을 기다리는 중… (최대 5분, 앱 팝업에서 비번 입력)",
                    "Waiting for approval in the wallet app… (up to 5 minutes; type your password there)"
                )
            );
        }
    })
    .await?;
    let success = out.status == "approved";

    if cli.json {
        let mut body = serde_json::json!({
            "status": out.status,
            "tx_hash": out.tx_hash,
            "detail": out.detail,
            "explorer": out.explorer,
        });
        if let Some(a) = &out.agent {
            body["agent"] = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
        }
        if !out.agent_note.is_empty() {
            body["agent_note"] = serde_json::Value::String(out.agent_note.clone());
        }
        print_json(&body)?;
    } else {
        if let Some(a) = &out.agent {
            println!("{}", agent_line(a));
        } else if !out.agent_note.is_empty() {
            println!("{}", out.agent_note);
        }
        match out.status.as_str() {
            "approved" => {
                println!("{}", ts!("✓ 승인됨", "✓ Approved"));
                if !out.tx_hash.is_empty() {
                    println!("  tx    {}", out.tx_hash);
                }
                if !out.explorer.is_empty() {
                    println!("{}", tf!("  보기  {}", "  view  {}", out.explorer));
                }
            }
            "rejected" => println!(
                "{}",
                ts!("✗ 사용자가 거부했어요.", "✗ The user rejected it.")
            ),
            // 전송 여부 불명 시 재송금을 막기 위해 실패와 구분해 tx를 먼저 안내한다.
            "unknown" => {
                eprintln!(
                    "{}",
                    ts!(
                        "△ 전송 결과를 확인하지 못했어요 — 나갔을 수 있어요. 다시 보내기 전에 내역을 확인하세요.",
                        "△ The transfer's outcome couldn't be confirmed — it may have gone through. Check the history before sending again."
                    )
                );
                if !out.tx_hash.is_empty() {
                    eprintln!("  tx    {}", out.tx_hash);
                }
                if !out.explorer.is_empty() {
                    eprintln!("{}", tf!("  보기  {}", "  view  {}", out.explorer));
                }
                if !out.detail.is_empty() {
                    eprintln!("{}", out.detail);
                }
            }
            _ => eprintln!(
                "{}",
                tf!(
                    "✗ 실패: {}",
                    "✗ Failed: {}",
                    if out.detail.is_empty() {
                        ts!("알 수 없는 오류", "unknown error")
                    } else {
                        &out.detail
                    }
                )
            ),
        }
    }
    // 거부·실패는 `false`를 반환해 `main`이 stdout flush 후 종료코드 1로 종료하게 한다.
    Ok(success)
}

/// x402 리소스를 가져오고 성공(미결제 수신 또는 정산 완료) 여부를 반환한다.
async fn cmd_fetch(cli: &Cli, rest: &[String]) -> Result<bool, String> {
    let url = rest.first().ok_or_else(|| {
        ts!(
            "URL 이 필요해요.\n\nkura fetch <URL> [--method POST] [--data '{...}'] [--memo \"사유\"]",
            "A URL is required.\n\nkura fetch <URL> [--method POST] [--data '{...}'] [--memo \"reason\"]"
        )
        .to_string()
    })?;
    let memo = cli.opts.get("memo").map(String::as_str);
    let agent_id = agent_opt(cli)?;
    // 전송 전에 `--method`·`--data`를 검증한다.
    let data = match cli.opts.get("data") {
        Some(d) => Some(serde_json::from_str::<serde_json::Value>(d).map_err(|e| {
            tf!(
                "--data 가 JSON 이 아니에요: {e}",
                "--data isn't valid JSON: {e}"
            )
        })?),
        None => None,
    };
    let request = FetchRequest::build(
        cli.opts.get("method").map(String::as_str),
        &[],
        data.as_ref(),
    )?;

    if !cli.json {
        println!(
            "{}",
            ts!(
                "리소스를 가져오는 중… (결제가 필요하면 지갑 앱 승인을 기다립니다, 최대 5분)",
                "Fetching the resource… (if it needs payment, this waits up to 5 minutes for your approval)"
            )
        );
    }
    let res = flow::run_x402(url, &request, memo, agent_id).await?;
    let (agent, agent_note, out) = (res.agent, res.agent_note, res.outcome);
    // 에이전트 조회 결과는 정보 표시용이며 종료코드 판정에 영향을 주지 않는다.
    let success = matches!(
        out,
        X402Outcome::NotPaid { .. } | X402Outcome::Paid { ok: true, .. }
    );

    if cli.json {
        print_json(&x402_json(&out, agent.as_ref(), &agent_note))?;
    } else {
        if let Some(a) = &agent {
            println!("{}", agent_line(a));
        } else if !agent_note.is_empty() {
            println!("{agent_note}");
        }
        match out {
            X402Outcome::NotPaid { http_status, body } => {
                println!(
                    "{}",
                    tf!(
                        "결제 불필요 (HTTP {http_status})\n",
                        "No payment required (HTTP {http_status})\n"
                    )
                );
                println!("{}", body.text);
            }
            X402Outcome::Declined { status, detail } => {
                if status == "rejected" {
                    eprintln!(
                        "{}",
                        ts!(
                            "✗ 사용자가 결제를 거부했어요.",
                            "✗ The user rejected the payment."
                        )
                    );
                } else {
                    eprintln!(
                        "{}",
                        tf!(
                            "✗ 결제 실패: {}",
                            "✗ Payment failed: {}",
                            if detail.is_empty() {
                                ts!("알 수 없는 오류", "unknown error")
                            } else {
                                &detail
                            }
                        )
                    );
                }
            }
            // 서명 전송 후 무응답(정산 여부 불명).
            X402Outcome::PaidNoContent { reason: _, notice } => {
                eprintln!(
                    "{}",
                    ts!(
                        "△ 결제가 정산됐는지 확인하지 못했어요 — 정산됐을 수 있어요.",
                        "△ Couldn't confirm whether the payment settled — it may have."
                    )
                );
                eprintln!("{notice}");
            }
            X402Outcome::Paid {
                notice,
                http_status,
                ok,
                amount,
                pay_to,
                resource,
                settlement,
                settlement_tx,
                settlement_explorer,
                body,
            } => {
                if ok {
                    println!(
                        "{}",
                        tf!(
                            "✓ 결제 완료 — {amount} USDC → {}",
                            "✓ Paid — {amount} USDC → {}",
                            shorten(&pay_to)
                        )
                    );
                } else {
                    println!(
                        "{}",
                        tf!(
                            "△ 서명·전송했으나 정산 실패 (HTTP {http_status})",
                            "△ Signed and sent, but settlement failed (HTTP {http_status})"
                        )
                    );
                }
                println!("{}", tf!("  리소스  {resource}", "  resource  {resource}"));
                // 판매자 증빙에 기재된 정산 tx(온체인 미검증).
                if !settlement_tx.is_empty() {
                    println!(
                        "{}",
                        tf!(
                            "  정산 tx {settlement_tx} (판매자 증빙)",
                            "  settle tx {settlement_tx} (seller's receipt)"
                        )
                    );
                    println!(
                        "{}",
                        tf!("  링크    {settlement_explorer}", "  link      {settlement_explorer}")
                    );
                }
                if !settlement.is_empty() {
                    // settlement는 base64(ASCII)이므로 바이트 슬라이스가 안전하다.
                    println!(
                        "{}",
                        tf!(
                            "  정산증빙  {}…",
                            "  receipt   {}…",
                            &settlement[..settlement.len().min(24)]
                        )
                    );
                }
                if !notice.is_empty() {
                    eprintln!("{notice}");
                }
                println!("\n{}", body.text);
            }
        }
    }
    Ok(success)
}

/// ERC-8004 대조 결과를 한 줄 요약으로 포맷한다(안전 판정 없이 사실만 표시).
fn agent_line(a: &AgentTrust) -> String {
    if !a.registered {
        return tf!(
            "온체인에 없는 에이전트 번호예요 (#{})",
            "No agent #{} exists on-chain",
            a.agent_id
        );
    }
    let w = match a.wallet_check.as_str() {
        "match" => ts!("등록 지갑 일치", "wallet matches"),
        "differs" => ts!("⚠ 등록 지갑과 다름", "⚠ differs from registered wallet"),
        "unset" => ts!("등록 지갑 없음", "no wallet on record"),
        _ => ts!("등록 지갑 모름", "wallet unknown"),
    };
    // 요청 URL이 없는 직접 송금에서는 도메인 대조 항목을 생략한다.
    if a.resource_domain.trim().is_empty() {
        return tf!("에이전트 #{} · {}", "Agent #{} · {}", a.agent_id, w);
    }
    let d = match a.domain_check.as_str() {
        "match" => ts!("기재 도메인 일치", "listed domain matches"),
        "differs" => ts!("⚠ 기재 도메인과 다름", "⚠ differs from listed domain"),
        _ => ts!("기재 도메인 모름", "listed domain unknown"),
    };
    tf!(
        "에이전트 #{} · {} · {}",
        "Agent #{} · {} · {}",
        a.agent_id,
        w,
        d
    )
}

/// `--agent` 옵션을 정수로 파싱한다(오타가 미조회로 묻히지 않도록 즉시 오류 반환).
fn agent_opt(cli: &Cli) -> Result<Option<u64>, String> {
    match cli.opts.get("agent") {
        Some(v) => Ok(Some(v.trim().parse::<u64>().map_err(|_| {
            tf!(
                "--agent 는 숫자여야 해요: {v:?}",
                "--agent must be a number: {v:?}"
            )
        })?)),
        None => Ok(None),
    }
}

fn x402_json(out: &X402Outcome, agent: Option<&AgentTrust>, agent_note: &str) -> serde_json::Value {
    let mut v = x402_outcome_json(out);
    if let Some(a) = agent {
        v["agent"] = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
    }
    if !agent_note.is_empty() {
        v["agent_lookup_note"] = serde_json::json!(agent_note);
    }
    v
}

fn x402_outcome_json(out: &X402Outcome) -> serde_json::Value {
    out.to_json()
}

// --- 표시 헬퍼 ---

fn print_json<T: serde::Serialize>(v: &T) -> Result<(), String> {
    let s = serde_json::to_string_pretty(v)
        .map_err(|e| tf!("직렬화 실패: {e}", "Couldn't serialize the output: {e}"))?;
    println!("{s}");
    Ok(())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 체인 ID에 대응하는 표시 라벨을 반환한다.
fn network_label_for(chain_id: u64) -> String {
    match chain_id {
        84_532 => ts!("Base Sepolia (테스트넷)", "Base Sepolia (testnet)").into(),
        8453 => ts!("Base 메인넷 · 실제 자금 ⚠️", "Base mainnet · real funds ⚠️").into(),
        id => tf!("체인 {id}", "chain {id}"),
    }
}

/// 내역 `status` 코드를 지정 언어 라벨로 변환한다(테스트 결정성을 위해 언어를 인자로 받음).
fn status_label(status: &str, lang: Lang) -> &str {
    let (ko, en) = match status {
        "sent" => ("보냄", "sent"),
        "blocked" => ("차단됨", "blocked"),
        "failed" => ("실패", "failed"),
        "signed" => ("서명됨(정산대기)", "signed (awaiting settlement)"),
        "settled" => ("정산됨", "settled"),
        "settle_failed" => ("정산실패", "settlement failed"),
        "unknown" => ("확인 필요", "unconfirmed"),
        "received" => ("받음", "received"),
        "reverted" => ("되돌려짐", "reverted"),
        "expired" => ("만료(안 나감)", "expired (not paid)"),
        // 미정의 상태 코드는 원문을 그대로 표시한다.
        other => return other,
    };
    match lang {
        Lang::Ko => ko,
        Lang::En => en,
    }
}

/// 사람 표시용 소수점 끝 0 제거(JSON 출력에는 raw 값 유지).
fn trim_zeros(s: &str) -> String {
    if !s.contains('.') {
        return s.to_string();
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() {
        "0".into()
    } else {
        t.to_string()
    }
}

/// 0x 주소·해시를 앞 6자·뒤 4자로 축약한다.
fn shorten(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "-".into();
    }
    if s.len() <= 12 {
        return s.to_string();
    }
    format!("{}…{}", &s[..6], &s[s.len() - 4..])
}

/// `now - ts`를 상대 시간 문자열로 변환한다(테스트 결정성을 위해 언어를 인자로 받음).
fn rel_time(now: u64, ts: u64, lang: Lang) -> String {
    let d = now.saturating_sub(ts);
    match lang {
        Lang::Ko => {
            if d < 60 {
                "방금".into()
            } else if d < 3_600 {
                format!("{}분 전", d / 60)
            } else if d < 86_400 {
                format!("{}시간 전", d / 3_600)
            } else {
                format!("{}일 전", d / 86_400)
            }
        }
        Lang::En => {
            if d < 60 {
                "just now".into()
            } else if d < 3_600 {
                format!("{}m ago", d / 60)
            } else if d < 86_400 {
                format!("{}h ago", d / 3_600)
            } else {
                format!("{}d ago", d / 86_400)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 무응답(`PaidNoContent`)과 정산 실패 응답에서 `payment: "unknown"`, `paid: true`를 유지한다.
    #[test]
    fn unknown_and_settlement_failure_keep_paid_guard() {
        let no_content = x402_outcome_json(&X402Outcome::PaidNoContent {
            reason: "unknown".into(),
            notice: "정산됐을 수 있어요".into(),
        });
        assert_eq!(no_content["paid"], true);
        assert_eq!(no_content["payment"], "unknown");
        assert_eq!(no_content["status"], "unknown");
        assert_eq!(no_content["notice"], "정산됐을 수 있어요");

        let failed = x402_outcome_json(&X402Outcome::Paid {
            notice: String::new(),
            http_status: 402,
            ok: false,
            amount: "0.03".into(),
            pay_to: "0xabc".into(),
            resource: "https://ex.com/a".into(),
            settlement: String::new(),
            settlement_tx: String::new(),
            settlement_explorer: String::new(),
            body: kura_mcp::fetch::FetchedBody::text("nope"),
        });
        assert_eq!(failed["paid"], true);
        assert_eq!(failed["payment"], "unknown");
        assert_eq!(failed["status"], "settlement_failed");
    }

    #[test]
    fn parse_reads_subcommand_and_positionals() {
        let a = vec!["pay".into(), "0xabc".into(), "1.5".into()];
        match parse(&a) {
            Parsed::Run(c) => {
                assert_eq!(c.positionals, vec!["pay", "0xabc", "1.5"]);
                assert!(!c.json);
            }
            _ => panic!("Run 이어야 함"),
        }
    }

    #[test]
    fn parse_value_opts_both_forms() {
        let a = vec![
            "pay".into(),
            "0xabc".into(),
            "1".into(),
            "--token".into(),
            "ETH".into(),
            "--memo=커피값".into(),
        ];
        match parse(&a) {
            Parsed::Run(c) => {
                assert_eq!(c.opts.get("token").unwrap(), "ETH");
                assert_eq!(c.opts.get("memo").unwrap(), "커피값");
                assert_eq!(c.positionals, vec!["pay", "0xabc", "1"]);
            }
            _ => panic!("Run 이어야 함"),
        }
    }

    #[test]
    fn parse_json_flag_anywhere() {
        let a = vec!["balance".into(), "--json".into()];
        match parse(&a) {
            Parsed::Run(c) => assert!(c.json),
            _ => panic!("Run"),
        }
    }

    #[test]
    fn parse_help_and_version_short_circuit() {
        assert!(matches!(parse(&["--help".into()]), Parsed::Help));
        assert!(matches!(parse(&["-h".into()]), Parsed::Help));
        assert!(matches!(parse(&["--version".into()]), Parsed::Version));
        assert!(matches!(parse(&["-V".into()]), Parsed::Version));
        assert!(matches!(
            parse(&["pay".into(), "--help".into()]),
            Parsed::Help
        ));
    }

    /// `--agent` 옵션이 공백·`=` 두 형식 모두 파싱되는지 검증한다.
    #[test]
    fn parse_agent_option_both_forms() {
        for a in [
            vec!["fetch".into(), "u".into(), "--agent".into(), "7".into()],
            vec!["fetch".into(), "u".into(), "--agent=7".into()],
        ] {
            match parse(&a) {
                Parsed::Run(c) => assert_eq!(c.opts.get("agent").map(String::as_str), Some("7")),
                _ => panic!("Run 이어야 한다: {a:?}"),
            }
        }
    }

    #[test]
    fn parse_unknown_option_errors() {
        assert!(matches!(
            parse(&["status".into(), "--bogus".into()]),
            Parsed::Error(_)
        ));
        assert!(matches!(parse(&["--nope=1".into()]), Parsed::Error(_)));
    }

    #[test]
    fn parse_missing_value_errors() {
        assert!(matches!(
            parse(&["pay".into(), "--token".into()]),
            Parsed::Error(_)
        ));
    }

    #[test]
    fn parse_value_opt_rejects_dashed_next() {
        // `--`로 시작하는 다음 인자는 값 누락으로 거부하고 `--key=값`만 허용한다.
        let a = vec![
            "pay".into(),
            "a".into(),
            "1".into(),
            "--memo".into(),
            "--json".into(),
        ];
        assert!(matches!(parse(&a), Parsed::Error(_)));
        match parse(&["pay".into(), "a".into(), "1".into(), "--memo=--keep".into()]) {
            Parsed::Run(c) => assert_eq!(c.opts.get("memo").unwrap(), "--keep"),
            _ => panic!("Run"),
        }
    }

    #[test]
    fn trim_zeros_amounts() {
        assert_eq!(trim_zeros("0.000000000000000000"), "0");
        assert_eq!(trim_zeros("0.000000"), "0");
        assert_eq!(trim_zeros("19.920000"), "19.92");
        assert_eq!(trim_zeros("1.50"), "1.5");
        assert_eq!(trim_zeros("100"), "100");
        assert_eq!(trim_zeros("0"), "0");
    }

    #[test]
    fn shorten_addr() {
        assert_eq!(
            shorten("0x8b7ba5077d261739f5FeBB31B10167671e590161"),
            "0x8b7b…0161"
        );
        assert_eq!(shorten(""), "-");
        assert_eq!(shorten("short"), "short");
    }

    #[test]
    fn rel_time_buckets() {
        assert_eq!(rel_time(1000, 1000, Lang::Ko), "방금");
        assert_eq!(rel_time(1000, 970, Lang::Ko), "방금");
        assert_eq!(rel_time(1000, 880, Lang::Ko), "2분 전");
        assert_eq!(rel_time(10_000, 2_800, Lang::Ko), "2시간 전");
        assert_eq!(rel_time(200_000, 27_200, Lang::Ko), "2일 전");
        assert_eq!(rel_time(1000, 2000, Lang::Ko), "방금");
        assert_eq!(rel_time(1000, 1000, Lang::En), "just now");
        assert_eq!(rel_time(1000, 880, Lang::En), "2m ago");
        assert_eq!(rel_time(10_000, 2_800, Lang::En), "2h ago");
        assert_eq!(rel_time(200_000, 27_200, Lang::En), "2d ago");
    }

    #[test]
    fn status_ko_maps_known_and_passthrough() {
        assert_eq!(status_label("sent", Lang::Ko), "보냄");
        assert_eq!(status_label("settled", Lang::Ko), "정산됨");
        assert_eq!(status_label("sent", Lang::En), "sent");
        assert_eq!(status_label("settle_failed", Lang::En), "settlement failed");
        assert_eq!(status_label("weird", Lang::Ko), "weird");
        assert_eq!(status_label("weird", Lang::En), "weird");
    }
}
