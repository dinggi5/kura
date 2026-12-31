// Kura CLI 어댑터 진입점. MCP 서버와 `kura_mcp` 코어 모듈을 공유한다.
// 비밀번호는 인자로 받지 않으며, 결제 명령은 GUI 파일 IPC 승인을 거쳐 실행한다.

use std::process::ExitCode;

use kura_mcp::chain::active_chain;
use kura_mcp::{tf, ts};

mod cached;
mod cli;
mod format;
mod pay;
mod read;
mod services;
#[cfg(test)]
mod tests;
mod worker;

use cli::{help, parse, Parsed, VERSION};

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
                "안내: Arc 네트워크 지원이 종료되어 안전을 위해 Base 테스트넷으로 동작 중입니다. 지갑 앱 설정에서 Base 네트워크를 골라 저장하십시오.",
                "Notice: Arc network support has ended, so Kura is safely running on Base Testnet. Pick a Base network in the wallet app Settings and save."
            )
        );
    }
    let rest = &cli.positionals[cli.positionals.len().min(1)..];

    // 파이프 출력 시 stdout 버퍼 flush를 보장하기 위해 `process::exit` 대신 `ExitCode`를 반환한다.
    let result: Result<bool, String> = match cmd {
        "status" => read::cmd_status(&cli).await.map(|_| true),
        "balance" | "balances" => read::cmd_balance(&cli).await.map(|_| true),
        "history" => read::cmd_history(&cli).await.map(|_| true),
        "services" => read::cmd_services(&cli).map(|_| true),
        "pay" => pay::cmd_pay(&cli, rest).await,
        "fetch" => pay::cmd_fetch(&cli, rest).await,
        "worker" => worker::cmd_worker(&cli, rest).await,
        other => {
            let help = help();
            Err(tf!(
                "알 수 없는 명령입니다: {other}\n\n{help}",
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
