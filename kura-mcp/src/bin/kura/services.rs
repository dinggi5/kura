// `kura services` 하위 명령의 필터링·JSON 직렬화·한/영 터미널 출력 포맷터.

use kura_mcp::chain::ChainConfig;
use kura_mcp::i18n::Lang;
use kura_mcp::policy::{
    filter_catalog_services, ServiceEntry, BASE_MAINNET_ID, BASE_SEPOLIA_ID, CATALOG_CATEGORIES,
    CATALOG_VERIFIED_AT,
};
use serde::Serialize;

const NOTICE_EN: &str = "Example list only — not auto-trusted or auto-approved. Confirm the live price in the 402 response and approval window.";
const NOTICE_KO: &str = "안내: 예시 목록이며 자동 신뢰·자동 승인 대상이 아닙니다. 최신 가격과 조건은 402 응답과 승인 창에서 확인하십시오.";

#[derive(Serialize)]
struct CliServiceItem<'a> {
    id: &'a str,
    name: &'a str,
    category: &'a str,
    chain_id: u64,
    network: &'a str,
    origin: &'a str,
    method: &'a str,
    url: &'a str,
    approx_usdc: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_body: Option<serde_json::Value>,
    docs_url: &'a str,
    summary_ko: &'a str,
    summary_en: &'a str,
    note_ko: &'a str,
    note_en: &'a str,
}

#[derive(Serialize)]
pub(crate) struct CliServicesJson<'a> {
    chain_id: u64,
    network: &'static str,
    all_networks: bool,
    verified_at: &'static str,
    categories: &'static [&'static str],
    notice: &'static str,
    services: Vec<CliServiceItem<'a>>,
}

/// 지정 체인과 옵션으로 정적 카탈로그를 조회한다(알 수 없는 카테고리는 현재 언어로 오류 반환).
pub(crate) fn query_services(
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
    lang: Lang,
) -> Result<Vec<&'static ServiceEntry>, String> {
    let filter_chain = (!all_networks).then_some(chain.chain_id);
    filter_catalog_services(category, filter_chain).map_err(|_| {
        let raw = category.unwrap_or_default().trim();
        let kinds = CATALOG_CATEGORIES.join(", ");
        match lang {
            Lang::Ko => format!("알 수 없는 카테고리입니다: {raw:?} (지원: {kinds})"),
            Lang::En => format!("Unknown category: {raw:?} (supported: {kinds})"),
        }
    })
}

/// `kura services --json` 출력 구조체를 생성한다.
pub(crate) fn services_json(
    entries: &[&'static ServiceEntry],
    chain: ChainConfig,
    all_networks: bool,
) -> CliServicesJson<'static> {
    let services = entries
        .iter()
        .map(|entry| CliServiceItem {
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
            summary_ko: entry.summary_ko.as_ref(),
            summary_en: entry.summary_en.as_ref(),
            note_ko: entry.note_ko.as_ref(),
            note_en: entry.note_en.as_ref(),
        })
        .collect();
    CliServicesJson {
        chain_id: chain.chain_id,
        network: chain.x402_network_v1,
        all_networks,
        verified_at: CATALOG_VERIFIED_AT,
        categories: CATALOG_CATEGORIES,
        notice: NOTICE_EN,
        services,
    }
}

fn network_label(chain_id: u64, lang: Lang) -> String {
    match (chain_id, lang) {
        (BASE_MAINNET_ID, Lang::Ko) => "Base 메인넷".into(),
        (BASE_MAINNET_ID, Lang::En) => "Base mainnet".into(),
        (BASE_SEPOLIA_ID, Lang::Ko) => "Base Sepolia (테스트넷)".into(),
        (BASE_SEPOLIA_ID, Lang::En) => "Base Sepolia (testnet)".into(),
        (id, Lang::Ko) => format!("체인 {id}"),
        (id, Lang::En) => format!("chain {id}"),
    }
}

/// 검증된 x402 예시 서비스 목록을 지정 언어로 터미널 출력용 문자열로 포맷한다.
pub(crate) fn format_services(
    entries: &[&ServiceEntry],
    chain_id: u64,
    all_networks: bool,
    lang: Lang,
) -> String {
    let mut out = Vec::new();
    let header = match (all_networks, lang) {
        (true, Lang::Ko) => format!("검증된 x402 예시 서비스 (전체 네트워크 · 기준일 {CATALOG_VERIFIED_AT})"),
        (true, Lang::En) => format!("Verified x402 example services (all networks · verified {CATALOG_VERIFIED_AT})"),
        (false, Lang::Ko) => format!(
            "검증된 x402 예시 서비스 ({} · 기준일 {CATALOG_VERIFIED_AT})",
            network_label(chain_id, lang)
        ),
        (false, Lang::En) => format!(
            "Verified x402 example services ({} · verified {CATALOG_VERIFIED_AT})",
            network_label(chain_id, lang)
        ),
    };
    out.push(header);

    if entries.is_empty() {
        out.push(String::new());
        out.push(
            match lang {
                Lang::Ko => "조건에 맞는 서비스가 없습니다. 다른 네트워크 예시를 보려면 --all 옵션을 붙이십시오.",
                Lang::En => "No matching services. Pass --all to see examples on other networks.",
            }
            .into(),
        );
    } else {
        for entry in entries {
            out.push(String::new());
            out.push(format!(
                "[{}] {}  (~{} USDC · {})",
                entry.category, entry.name, entry.approx_usdc, entry.network
            ));
            out.push(format!("  {} {}", entry.method, entry.url));
            let summary = match lang {
                Lang::Ko => entry.summary_ko.as_ref(),
                Lang::En => entry.summary_en.as_ref(),
            };
            out.push(format!("  {summary}"));
            if let Some(body) = entry.sample_body.as_deref() {
                out.push(format!("  body  {body}"));
            }
        }
    }

    out.push(String::new());
    out.push(
        match lang {
            Lang::Ko => NOTICE_KO,
            Lang::En => NOTICE_EN,
        }
        .into(),
    );
    out.join("\n")
}
