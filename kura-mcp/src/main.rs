// Kura MCP 어댑터(stdio) 진입점.
// 읽기 전용 도구(get_wallet_status·get_balances·get_history·list_services·lookup_agent)와
// GUI 파일 IPC 승인을 거치는 결제 도구(request_payment·x402_fetch)를 제공한다.
// 보안 불변식: 비밀번호·개인키는 MCP에 노출되지 않으며 서명·전송·한도·긴급잠금은 GUI 앱이 강제한다.

mod server;

use kura_mcp::{agent, payment};
use rmcp::{transport::stdio, ServiceExt};
use server::WalletServer;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if kura_mcp::chain::fell_back_from_legacy_arc() {
        eprintln!(
            "[kura] Arc 네트워크 지원이 종료되어 안전을 위해 Base Sepolia(테스트넷)로 동작합니다. 지갑 앱 설정에서 Base 네트워크를 골라 저장하십시오."
        );
    }
    let service = WalletServer::new().serve(stdio()).await?;

    // GUI가 연결 상태를 표시할 수 있도록 클라이언트 이름으로 하트비트를 주기적으로 갱신하고 종료 시 제거한다.
    // `KURA_AGENT`로 띄운 사이드카는 AI별 생존 표시와 키 보유 여부도 같은 주기로 남긴다.
    let client = service
        .peer_info()
        .map(|i| i.client_info.name.clone())
        .unwrap_or_default();
    let beat = tokio::spawn(async move {
        loop {
            let _ = payment::write_mcp_heartbeat(&client);
            agent::write_alive();
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    service.waiting().await?;
    beat.abort();
    payment::clear_mcp_heartbeat();
    agent::clear_alive();
    Ok(())
}
