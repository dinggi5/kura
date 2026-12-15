// 읽기 전용 CLI 하위 명령(`status`·`balance`·`history`).
// 비밀 정보 없이 지갑 상태·잔액·거래 내역을 사람용 또는 JSON으로 출력한다.

use kura_mcp::chain::active_chain;
use kura_mcp::i18n::lang;
use kura_mcp::wallet;
use kura_mcp::{tf, ts};

use crate::cli::Cli;
use crate::format::{
    network_label_for, now_secs, print_json, rel_time, shorten, status_label, trim_zeros,
};

pub(crate) async fn cmd_status(cli: &Cli) -> Result<(), String> {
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

pub(crate) async fn cmd_balance(cli: &Cli) -> Result<(), String> {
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

pub(crate) async fn cmd_history(cli: &Cli) -> Result<(), String> {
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
