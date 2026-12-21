// ERC-8004 IdentityRegistry·ReputationRegistry 온체인 RPC 조회.
// 타임아웃과 체인 ID 검증을 적용해 느린 RPC나 타 체인 오독을 막는다.

use alloy::primitives::{Address, U256};
use alloy::providers::ProviderBuilder;
use alloy::sol;
use std::time::Duration;

use crate::chain::active_chain;
use crate::wallet::{effective_rpc, redact_urls};
use crate::{tf, ts};

use super::parse::{domains_from_token_uri, name_from_token_uri};
use super::AgentRecord;

/// 조회 전체 타임아웃. 결제 경로 앞단의 선택 기능이므로 느린 RPC가 결제를 막지 않게 상한을 둔다.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

sol! {
    #[sol(rpc)]
    interface IIdentityRegistry {
        function ownerOf(uint256 tokenId) external view returns (address);
        function tokenURI(uint256 tokenId) external view returns (string);
        function getAgentWallet(uint256 agentId) external view returns (address);
    }

    #[sol(rpc)]
    interface IReputationRegistry {
        function getClients(uint256 agentId) external view returns (address[]);
    }
}

/// 컨트랙트 호출 실패가 revert(미등록 토큰)인지 판별한다(네트워크 실패를 미등록으로 오탐 방지).
pub(super) fn is_revert(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("revert") || e.contains("execution error")
}

/// 활성 체인의 ERC-8004 레지스트리에서 에이전트 기록을 조회한다(타임아웃 적용).
pub async fn lookup(agent_id: u64) -> Result<AgentRecord, String> {
    tokio::time::timeout(LOOKUP_TIMEOUT, lookup_inner(agent_id))
        .await
        .map_err(|_| {
            ts!(
                "에이전트 조회가 시간(10초) 안에 끝나지 않았습니다.",
                "The agent lookup didn't finish in time (10s)."
            )
            .to_string()
        })?
}

async fn lookup_inner(agent_id: u64) -> Result<AgentRecord, String> {
    let chain = active_chain();
    let identity = chain.erc8004_identity.ok_or_else(|| {
        ts!(
            "이 네트워크에는 ERC-8004 레지스트리가 없습니다.",
            "There is no ERC-8004 registry on this network."
        )
        .to_string()
    })?;

    let provider = ProviderBuilder::new()
        .connect(&effective_rpc())
        .await
        .map_err(|e| {
            tf!(
                "RPC 서버에 연결하지 못했습니다: {}",
                "Couldn't reach the RPC server: {}",
                redact_urls(&e.to_string())
            )
        })?;

    // 지정 RPC의 체인 ID가 활성 체인과 일치하는지 먼저 검증해 타 체인 레지스트리 오독을 막는다.
    let got = alloy::providers::Provider::get_chain_id(&provider)
        .await
        .map_err(|e| {
            tf!(
                "RPC의 체인을 확인하지 못했습니다: {}",
                "Couldn't check the RPC's chain: {}",
                redact_urls(&e.to_string())
            )
        })?;
    if got != chain.chain_id {
        return Err(tf!(
            "지정한 RPC 가 다른 체인(id {})에 붙어 있어 에이전트를 조회하지 않았습니다.",
            "The custom RPC is on a different chain (id {}), so the agent wasn't looked up.",
            got
        ));
    }

    let id = U256::from(agent_id);
    let registry = IIdentityRegistry::new(identity, &provider);

    // `ownerOf` revert는 미등록으로 처리하고, 그 외 통신 오류는 에러로 전파한다.
    let owner = match registry.ownerOf(id).call().await {
        Ok(a) => a,
        Err(e) => {
            let msg = e.to_string();
            if is_revert(&msg) {
                return Ok(AgentRecord {
                    agent_id,
                    chain_id: chain.chain_id,
                    registered: false,
                    owner: String::new(),
                    wallet: String::new(),
                    token_uri: String::new(),
                    uri_domain: String::new(),
                    service_domains: Vec::new(),
                    declared_name: String::new(),
                    feedback_clients: None,
                });
            }
            return Err(tf!(
                "에이전트를 조회하지 못했습니다: {}",
                "Couldn't read the agent record: {}",
                redact_urls(&msg)
            ));
        }
    };

    // 등록 확인 후 나머지 세 호출을 병렬 수행한다.
    let reputation = chain.erc8004_reputation;
    let (uri, wallet, clients) = tokio::join!(
        async { registry.tokenURI(id).call().await },
        async { registry.getAgentWallet(id).call().await },
        async {
            match reputation {
                Some(rep) => IReputationRegistry::new(rep, &provider)
                    .getClients(id)
                    .call()
                    .await
                    .map(|v| v.len()),
                None => Ok(0),
            }
        }
    );

    // 등록된 에이전트의 tokenURI·wallet 조회 실패를 빈 값으로 접으면 불일치 경고가 은폐되므로 에러로 반환한다.
    let token_uri = uri.map_err(|e| {
        tf!(
            "에이전트 URI 를 조회하지 못했습니다: {}",
            "Couldn't read the agent URI: {}",
            redact_urls(&e.to_string())
        )
    })?;
    let wallet_addr = wallet.map_err(|e| {
        tf!(
            "등록 지갑을 조회하지 못했습니다: {}",
            "Couldn't read the registered wallet: {}",
            redact_urls(&e.to_string())
        )
    })?;
    let wallet = if wallet_addr == Address::ZERO {
        String::new() // 미설정(0x0)
    } else {
        wallet_addr.to_string()
    };
    // 피드백 조회 실패는 신원 대조를 막지 않고 `None`(모름)으로 남긴다.
    let feedback_clients = clients.ok().map(|n| n.min(u32::MAX as usize) as u32);

    let service_domains = domains_from_token_uri(&token_uri);
    Ok(AgentRecord {
        agent_id,
        chain_id: chain.chain_id,
        registered: true,
        owner: owner.to_string(),
        uri_domain: service_domains.first().cloned().unwrap_or_default(),
        service_domains,
        declared_name: name_from_token_uri(&token_uri).unwrap_or_default(),
        token_uri,
        wallet,
        feedback_clients,
    })
}
