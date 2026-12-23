// MCP `list_services` 응답 직렬화 빌더(오프라인 정적 카탈로그 조회 전용).

use kura_mcp::chain::ChainConfig;
use kura_mcp::policy::{
    filter_catalog_services, ServiceEntry, CATALOG_CATEGORIES, CATALOG_VERIFIED_AT,
};
use serde::Serialize;

/// `list_services` 응답에 항상 포함하는 안내(자동 신뢰·자동 승인 대상 아님 명시).
pub(super) const SERVICES_NOTICE: &str = "Verified example endpoints only — not endorsements, \
auto-trusted sellers, or auto-approved payments. Prices and availability can change; confirm \
the live price in the 402 response and let the user approve in Kura.";

#[derive(Serialize)]
pub(super) struct ServiceItem<'a> {
    pub(super) id: &'a str,
    pub(super) name: &'a str,
    pub(super) category: &'a str,
    pub(super) chain_id: u64,
    pub(super) network: &'a str,
    pub(super) origin: &'a str,
    pub(super) method: &'a str,
    pub(super) url: &'a str,
    pub(super) approx_usdc: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sample_body: Option<serde_json::Value>,
    pub(super) docs_url: &'a str,
    pub(super) summary: &'a str,
    pub(super) note: &'a str,
}

#[derive(Serialize)]
pub(super) struct ServicesResponse<'a> {
    pub(super) chain_id: u64,
    pub(super) network: &'static str,
    pub(super) all_networks: bool,
    pub(super) verified_at: &'static str,
    pub(super) categories: &'static [&'static str],
    pub(super) notice: &'static str,
    pub(super) services: Vec<ServiceItem<'a>>,
}

fn to_item(entry: &'static ServiceEntry) -> ServiceItem<'static> {
    ServiceItem {
        id: entry.id.as_ref(),
        name: entry.name.as_ref(),
        category: entry.category.as_ref(),
        chain_id: entry.chain_id,
        network: entry.network.as_ref(),
        origin: entry.origin.as_ref(),
        method: entry.method.as_ref(),
        url: entry.url.as_ref(),
        approx_usdc: entry.approx_usdc.as_ref(),
        sample_body: entry.sample_body_json(),
        docs_url: entry.docs_url.as_ref(),
        summary: entry.summary_en.as_ref(),
        note: entry.note_en.as_ref(),
    }
}

/// 지정 체인 스냅샷과 필터 인자로 `list_services` JSON 응답 구조체를 생성한다.
pub(super) fn list_services_response(
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
) -> Result<ServicesResponse<'static>, String> {
    let filter_chain = (!all_networks).then_some(chain.chain_id);
    let services = filter_catalog_services(category, filter_chain)?
        .into_iter()
        .map(to_item)
        .collect();
    Ok(ServicesResponse {
        chain_id: chain.chain_id,
        network: chain.x402_network_v1,
        all_networks,
        verified_at: CATALOG_VERIFIED_AT,
        categories: CATALOG_CATEGORIES,
        notice: SERVICES_NOTICE,
        services,
    })
}
