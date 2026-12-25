// x402 서비스 응답 직렬화(MCP `list_services`와 CLI `kura services --json` 단일 정본).
// 내장 검증 예시와 데이터 폴더의 사용자 추가 서비스(`custom_services.json`)를 병합해 반환한다.

use std::path::Path;

use serde::Serialize;

use crate::chain::ChainConfig;
use crate::policy::{
    all_services_in, catalog_services, filter_service_entries, ServiceEntry, CATALOG_CATEGORIES,
    CATALOG_VERIFIED_AT,
};

/// 카탈로그 JSON 응답에 항상 포함하는 안내(자동 신뢰·자동 승인 대상 아님 명시).
pub const SERVICES_NOTICE: &str = "Verified example endpoints and your local custom services only — \
not endorsements, auto-trusted sellers, or auto-approved payments. Prices and availability can change; \
confirm the live price in the 402 response and let the user approve in Kura.";

#[derive(Serialize)]
pub struct ServiceItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub chain_id: u64,
    pub network: String,
    pub origin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    pub url: String,
    pub approx_usdc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_body: Option<serde_json::Value>,
    pub docs_url: String,
    pub summary: String,
    pub note: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
}

#[derive(Serialize)]
pub struct ServicesResponse {
    pub chain_id: u64,
    pub network: &'static str,
    pub all_networks: bool,
    pub verified_at: &'static str,
    pub categories: Vec<String>,
    pub notice: &'static str,
    pub services: Vec<ServiceItem>,
}

fn collect_categories(entries: &[ServiceEntry]) -> Vec<String> {
    let mut out: Vec<String> = CATALOG_CATEGORIES.iter().map(|s| (*s).to_string()).collect();
    for entry in entries {
        let lower = entry.category.to_lowercase();
        if !out.iter().any(|c| c.to_lowercase() == lower) {
            out.push(entry.category.to_string());
        }
    }
    out
}

fn to_item(entry: &ServiceEntry) -> ServiceItem {
    ServiceItem {
        id: entry.id.to_string(),
        name: entry.name.to_string(),
        category: entry.category.to_string(),
        chain_id: entry.chain_id,
        network: entry.network.to_string(),
        origin: entry.origin.to_string(),
        method: entry.method.to_string(),
        url: entry.url.to_string(),
        approx_usdc: entry.approx_usdc.to_string(),
        sample_body: entry.sample_body_json(),
        docs_url: entry.docs_url.to_string(),
        summary: entry.summary_en.to_string(),
        note: entry.note_en.to_string(),
        custom: entry.custom,
    }
}

/// 지정 데이터 폴더의 사용자 추가 서비스를 내장 카탈로그와 병합해 반환한다.
pub fn load_all_services(dir: Option<&Path>) -> Vec<ServiceEntry> {
    match dir {
        Some(d) => all_services_in(d).0,
        None => catalog_services().to_vec(),
    }
}

/// 이미 필터링된 카탈로그 항목 목록으로 공통 JSON 응답 구조체를 만든다.
pub fn services_response_from(
    entries: &[ServiceEntry],
    chain: ChainConfig,
    all_networks: bool,
) -> ServicesResponse {
    ServicesResponse {
        chain_id: chain.chain_id,
        network: chain.x402_network_v1,
        all_networks,
        verified_at: CATALOG_VERIFIED_AT,
        categories: collect_categories(entries),
        notice: SERVICES_NOTICE,
        services: entries.iter().map(to_item).collect(),
    }
}

/// 지정 데이터 폴더와 체인 스냅샷·필터 인자로 공통 JSON 응답 구조체를 생성한다.
pub fn list_services_response_in(
    dir: Option<&Path>,
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
) -> Result<ServicesResponse, String> {
    let filter_chain = (!all_networks).then_some(chain.chain_id);
    let all = load_all_services(dir);
    let entries = filter_service_entries(&all, category, filter_chain)?;
    Ok(services_response_from(&entries, chain, all_networks))
}

/// 활성 데이터 폴더와 체인 스냅샷·필터 인자로 공통 JSON 응답 구조체를 생성한다.
pub fn list_services_response(
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
) -> Result<ServicesResponse, String> {
    let dir = crate::wallet::data_dir().ok();
    list_services_response_in(dir.as_deref(), category, all_networks, chain)
}
