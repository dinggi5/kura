// 실 x402 엔드포인트 라이브 정산 예제.
// 실행 중인 dev 앱의 IPC(~/.kura, 기존 ~/.jigap 호환)로 서명 요청을 보내고 X-PAYMENT 재요청까지 확인한다.
// 실행: cargo run --example live_settle --manifest-path kura-mcp/Cargo.toml -- <url>

use kura_mcp::x402::SettlementEvidence;
use kura_mcp::{payment, x402};

#[tokio::main]
async fn main() {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://www.x402.org/protected".to_string());
    println!("▶ x402 라이브 정산 대상: {url}\n");

    let client = reqwest::Client::new();

    let resp = client.get(&url).send().await.expect("요청 실패");
    let status = resp.status().as_u16();
    if status != 402 {
        let body = resp.text().await.unwrap_or_default();
        println!("결제 불필요(HTTP {status}). 본문:\n{body}");
        return;
    }

    // 본문을 소비하기 전에 헤더와 리다이렉트 후 최종 URL을 먼저 확보한다.
    let final_url = resp.url().clone();
    let pr_header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let body402 = resp.text().await.unwrap_or_default();
    let required = x402::parse_required(pr_header.as_deref(), &body402).expect("402 파싱 실패");
    let chain = kura_mcp::chain::active_chain();
    let req = x402::pick_requirement_for(&required, &chain).expect("지원 결제 요구 선택 실패");
    let amount = x402::base_units_to_usdc(&req.amount).expect("금액 변환 실패");
    // 승인 화면에 표시할 주소는 리다이렉트 이후의 최종 URL을 사용한다.
    let resource = final_url.to_string();
    println!(
        "402 수신 (x402Version={})\n  scheme={} network={}\n  amount={amount} USDC → payTo={}\n  resource={resource}\n",
        required.version, req.scheme, req.network, req.pay_to
    );

    if !payment::app_alive() {
        eprintln!("✗ dev 앱이 실행 중이 아니에요. `npm run tauri dev` 로 앱을 먼저 켜세요.");
        std::process::exit(1);
    }
    if payment::has_pending() {
        eprintln!("✗ 이미 대기 중인 결제 요청이 있어요. 먼저 처리하세요.");
        std::process::exit(1);
    }

    let memo = {
        let d = required.description(&req);
        if d.is_empty() {
            "x402 실엔드포인트 정산 테스트".to_string()
        } else {
            d
        }
    };
    let (id, _agent) = payment::write_x402_request(
        req.pay_to.trim(),
        &amount,
        &memo,
        &resource,
        None,
        chain.chain_id,
    )
    .expect("요청 작성 실패");
    println!("→ 지갑 앱에 서명 요청 보냄. 팝업에서 비번으로 승인하세요(최대 5분)…\n");

    let result = match payment::await_result(&id, payment::APPROVAL_TIMEOUT).await {
        Some(r) => r,
        None => {
            eprintln!("✗ 승인 시간 초과(5분).");
            std::process::exit(1);
        }
    };
    if result.status != "approved" {
        eprintln!(
            "✗ 승인되지 않음: status={} detail={}",
            result.status, result.detail
        );
        std::process::exit(1);
    }
    let signed = result.x402.expect("승인됐는데 서명 페이로드가 없음");
    println!("✓ 사람 승인 + GUI 서명 완료. X-PAYMENT 조립 후 재요청…\n");

    // 정산 전 재시도(replay) 테스트를 위해 유효창 내 서명 페이로드를 임시 저장한다.
    let saved = serde_json::json!({
        "url": url, "version": required.version, "scheme": req.scheme, "network": req.network,
        "signed": signed,
    });
    let _ = std::fs::write("/tmp/x402_replay.json", saved.to_string());
    println!("  (서명 저장: /tmp/x402_replay.json)\n");

    let sub = required
        .build_submission(&req, &signed)
        .expect("결제 헤더 조립 실패");
    if let Ok(d) = base64_decode(&sub.value) {
        println!("  보낸 {}(디코드): {d}\n", sub.header_name);
    }
    let paid = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .expect("HTTP 클라이언트 생성 실패")
        .get(final_url)
        .header(sub.header_name, &sub.value)
        .send()
        .await
        .expect("결제 재요청 실패");
    let paid_status = paid.status().as_u16();
    println!("◀ 재요청 응답: HTTP {paid_status}");
    for (k, v) in paid.headers().iter() {
        println!("    [hdr] {k}: {}", v.to_str().unwrap_or("<비ASCII>"));
    }
    let settlement = paid
        .headers()
        .get(sub.response_header)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_default();
    let re_pr = paid
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let expect =
        x402::SettlementExpect::new(required.version, chain.chain_id, &signed.authorization);
    let evidence = x402::classify_settlement(paid.status().is_success(), &settlement, &expect);
    if let Some((tx, success)) = evidence.record() {
        match payment::record_settlement(chain.chain_id, &signed.authorization.nonce, tx, success) {
            Ok(()) => println!("  정산 기록됨 → GUI 내역 갱신 대상: tx={tx} success={success}"),
            Err(e) => println!("  ⚠ 정산 기록 실패: {e}"),
        }
    }
    if let Some(pr) = re_pr {
        if let Ok(decoded) = base64_decode(&pr) {
            println!("  재발급 payment-required(디코드, 에러 사유 가능): {decoded}");
        }
    }
    let body = paid.text().await.unwrap_or_default();
    println!("  본문:\n{body}");

    match evidence {
        SettlementEvidence::Verified { tx } => println!("판매자가 정산 성공을 보고했습니다. tx={tx}"),
        SettlementEvidence::Pending { tx } => {
            eprintln!("판매자가 정산 대기 중이라고 알려 왔습니다. 아직 온체인 정산을 확인하지 못했습니다. 자동으로 재시도하거나 다시 결제하지 마세요. tx={tx}");
            if !(200..300).contains(&paid_status) {
                std::process::exit(1);
            }
        }
        SettlementEvidence::Unverified => eprintln!("응답을 받았지만 정산 증빙을 확인하지 못했습니다. 다시 결제하지 말고 지갑 내역을 확인하세요."),
        SettlementEvidence::Failed { .. } | SettlementEvidence::HttpRejected => {
            eprintln!("정산 여부를 확인하지 못했습니다(HTTP {paid_status}). 다시 결제하지 말고 지갑 내역을 확인하세요.");
            std::process::exit(1);
        }
    }
}

fn base64_decode(s: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    let bytes = B64.decode(s.trim()).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}
