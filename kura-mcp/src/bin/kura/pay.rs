// 결제 CLI 하위 명령(`pay`·`fetch`).
// `kura_mcp::flow`의 승인·x402 흐름을 호출하고 결과를 터미널 또는 JSON으로 출력한다.

use kura_mcp::fetch::FetchRequest;
use kura_mcp::flow::{self, X402Outcome};
use kura_mcp::i18n::lang;
use kura_mcp::x402::SettlementEvidence;
use kura_mcp::{tf, ts};

use crate::cli::{agent_opt, Cli};
use crate::format::{
    agent_line, format_x402_notice, format_x402_outcome, print_json, x402_json, OutputStream,
};

/// 송금을 요청하고 승인(`approved`) 여부를 반환한다.
pub(crate) async fn cmd_pay(cli: &Cli, rest: &[String]) -> Result<bool, String> {
    let to = rest.first().ok_or_else(|| {
        ts!(
            "받는 주소가 필요합니다.\n\nkura pay <주소> <금액> [--token USDC|ETH] [--memo \"사유\"]",
            "A recipient address is required.\n\nkura pay <address> <amount> [--token USDC|ETH] [--memo \"reason\"]"
        )
        .to_string()
    })?;
    let amount = rest.get(1).ok_or_else(|| {
        ts!(
            "금액이 필요합니다.\n\nkura pay <주소> <금액> [--token USDC|ETH] [--memo \"사유\"]",
            "An amount is required.\n\nkura pay <address> <amount> [--token USDC|ETH] [--memo \"reason\"]"
        )
        .to_string()
    })?;
    let token = cli.opts.get("token").map(String::as_str).unwrap_or("USDC");
    let memo = cli.opts.get("memo").map(String::as_str).unwrap_or("");
    let project = cli.opts.get("project").map(String::as_str).unwrap_or("");
    let agent_id = agent_opt(cli)?;

    // 요청 파일이 실제로 작성된 뒤 대기 안내를 출력한다.
    let quiet = cli.json;
    let out = flow::run_payment_with(token, to, amount, memo, agent_id, project, || {
        if !quiet {
            // 요청 파일 생성 후 호출되므로 파이프 종료 시 패닉으로 취소 가드를 건너뛰어
            // 고아 요청이 남지 않도록 `println!` 대신 오류를 무시하는 `writeln!`을 사용한다.
            use std::io::Write;
            let _ = writeln!(
                std::io::stdout(),
                "{}",
                ts!(
                    "지갑 앱 승인을 기다리는 중… (최대 5분, 승인 창에서 비밀번호 입력)",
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
                ts!("✗ 사용자가 거부했습니다.", "✗ The user rejected it.")
            ),
            // 전송 여부 불명 시 재송금을 막기 위해 실패와 구분해 tx를 먼저 안내한다.
            "unknown" => {
                eprintln!(
                    "{}",
                    ts!(
                        "△ 전송 결과를 확인하지 못했습니다 — 이미 나갔을 수 있습니다. 다시 보내기 전에 내역을 확인하십시오.",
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
                    "✗ 보내지 못했습니다: {}",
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

// 콘텐츠를 받은 스크립트가 종료 코드만 보고 다시 결제하지 않도록 한다.
pub(crate) fn fetch_succeeded(out: &X402Outcome) -> bool {
    matches!(
        out,
        X402Outcome::NotPaid { .. }
            | X402Outcome::Cached { .. }
            | X402Outcome::Paid {
                http_status: 200..=299,
                evidence: SettlementEvidence::Verified { .. }
                    | SettlementEvidence::Unverified
                    | SettlementEvidence::Pending { .. },
                ..
            }
    )
}

pub(crate) async fn cmd_fetch(cli: &Cli, rest: &[String]) -> Result<bool, String> {
    let url = rest.first().ok_or_else(|| {
        ts!(
            "URL 이 필요합니다.\n\nkura fetch <URL> [--method POST] [--data '{...}'] [--memo \"사유\"]",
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
                "--data 가 JSON 이 아닙니다: {e}",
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
    let opts = flow::X402Options {
        project: cli.opts.get("project").cloned().unwrap_or_default(),
        fresh: cli.flags.contains("fresh"),
        ..Default::default()
    };
    let res = flow::run_x402_with(url, &request, memo, agent_id, &opts).await?;
    let (agent, agent_note, out) = (res.agent, res.agent_note, res.outcome);
    if cli.json {
        print_json(&x402_json(&out, agent.as_ref(), &agent_note))?;
        if matches!(
            out,
            X402Outcome::Paid {
                evidence: SettlementEvidence::Unverified | SettlementEvidence::Pending { .. },
                ..
            }
        ) {
            eprintln!("{}", format_x402_notice(&out, lang()));
        }
    } else {
        if let Some(a) = &agent {
            println!("{}", agent_line(a));
        } else if !agent_note.is_empty() {
            println!("{agent_note}");
        }
        for (stream, line) in format_x402_outcome(&out, lang()) {
            match stream {
                OutputStream::Stdout => println!("{line}"),
                OutputStream::Stderr => eprintln!("{line}"),
            }
        }
    }
    Ok(fetch_succeeded(&out))
}
