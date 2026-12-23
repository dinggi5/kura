// 검증된 x402 예시 서비스 응답 직렬화(MCP `list_services`와 CLI `kura services --json` 단일 정본).

use serde::Serialize;

use crate::chain::ChainConfig;
use crate::policy::{
    filter_catalog_services, ServiceEntry, CATALOG_CATEGORIES, CATALOG_VERIFIED_AT,
};

/// 카탈로그 JSON 응답에 항상 포함하는 안내(자동 신뢰·자동 승인 대상 아님 명시).
pub const SERVICES_NOTICE: &str = "Verified example endpoints only — not endorsements, \
auto-trusted sellers, or auto-approved payments. Prices and availability can change; confirm \
the live price in the 402 response and let the user approve in Kura.";

#[derive(Serialize)]
pub struct ServiceItem<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub category: &'a str,
    pub chain_id: u64,
    pub network: &'a str,
    pub origin: &'a str,
    pub method: &'a str,
    pub url: &'a str,
    pub approx_usdc: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_body: Option<serde_json::Value>,
    pub docs_url: &'a str,
    pub summary: &'a str,
    pub note: &'a str,
}

#[derive(Serialize)]
pub struct ServicesResponse<'a> {
    pub chain_id: u64,
    pub network: &'static str,
    pub all_networks: bool,
    pub verified_at: &'static str,
    pub categories: &'static [&'static str],
    pub notice: &'static str,
    pub services: Vec<ServiceItem<'a>>,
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

/// 이미 필터링된 카탈로그 항목 목록으로 공통 JSON 응답 구조체를 만든다.
pub fn services_response_from(
    entries: &[&'static ServiceEntry],
    chain: ChainConfig,
    all_networks: bool,
) -> ServicesResponse<'static> {
    ServicesResponse {
        chain_id: chain.chain_id,
        network: chain.x402_network_v1,
        all_networks,
        verified_at: CATALOG_VERIFIED_AT,
        categories: CATALOG_CATEGORIES,
        notice: SERVICES_NOTICE,
        services: entries.iter().copied().map(to_item).collect(),
    }
}

/// 지정 체인 스냅샷과 필터 인자로 공통 JSON 응답 구조체를 생성한다.
pub fn list_services_response(
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
) -> Result<ServicesResponse<'static>, String> {
    let filter_chain = (!all_networks).then_some(chain.chain_id);
    let entries = filter_catalog_services(category, filter_chain)?;
    Ok(services_response_from(&entries, chain, all_networks))
}
