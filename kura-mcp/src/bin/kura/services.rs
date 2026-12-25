// `kura services` 하위 명령의 필터링·JSON 위임·한/영 터미널 출력 포맷터.
// `--json` 출력은 MCP `list_services`와 `kura_mcp::catalog`의 단일 응답 계약을 공유한다.

use std::path::Path;

use kura_mcp::catalog::{load_all_services, services_response_from, ServicesResponse, SERVICES_NOTICE};
use kura_mcp::chain::ChainConfig;
use kura_mcp::i18n::Lang;
use kura_mcp::policy::{
    collect_service_categories, filter_service_entries, ServiceEntry, BASE_MAINNET_ID,
    BASE_SEPOLIA_ID, CATALOG_VERIFIED_AT,
};

const NOTICE_KO: &str = "안내: 예시 및 로컬 추가 목록이며 자동 신뢰·자동 승인 대상이 아닙니다. 최신 가격과 조건은 402 응답과 승인 창에서 확인하십시오.";

/// 지정 데이터 폴더와 체인·옵션으로 x402 서비스 목록과 전체 지원 카테고리를 조회한다.
pub(crate) fn query_services_in(
    dir: Option<&Path>,
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
    lang: Lang,
) -> Result<(Vec<ServiceEntry>, Vec<String>), String> {
    let filter_chain = (!all_networks).then_some(chain.chain_id);
    let all = load_all_services(dir);
    let categories = collect_service_categories(&all);
    let entries = filter_service_entries(&all, category, filter_chain).map_err(|_| {
        let raw = category.unwrap_or_default().trim();
        let kinds = categories.join(", ");
        match lang {
            Lang::Ko => format!("알 수 없는 카테고리입니다: {raw:?} (지원: {kinds})"),
            Lang::En => format!("Unknown category: {raw:?} (supported: {kinds})"),
        }
    })?;
    Ok((entries, categories))
}

/// 활성 데이터 폴더의 사용자 추가 서비스를 포함해 x402 서비스 목록을 조회한다.
pub(crate) fn query_services(
    category: Option<&str>,
    all_networks: bool,
    chain: ChainConfig,
    lang: Lang,
) -> Result<(Vec<ServiceEntry>, Vec<String>), String> {
    let dir = kura_mcp::wallet::data_dir().ok();
    query_services_in(dir.as_deref(), category, all_networks, chain, lang)
}

/// `kura services --json` 출력 구조체를 MCP `list_services`와 동일한 스키마로 생성한다.
pub(crate) fn services_json(
    entries: &[ServiceEntry],
    categories: Vec<String>,
    chain: ChainConfig,
    all_networks: bool,
) -> ServicesResponse {
    services_response_from(entries, categories, chain, all_networks)
}

fn network_label(chain_id: u64, lang: Lang) -> String {
    match (chain_id, lang) {
        (BASE_MAINNET_ID, Lang::Ko) => "Base 메인넷".into(),
        (BASE_MAINNET_ID, Lang::En) => "Base mainnet".into(),
        (BASE_SEPOLIA_ID, Lang::Ko) => "Base 테스트넷".into(),
        (BASE_SEPOLIA_ID, Lang::En) => "Base Testnet".into(),
        (id, Lang::Ko) => format!("체인 {id}"),
        (id, Lang::En) => format!("chain {id}"),
    }
}

/// x402 서비스 목록을 지정 언어로 터미널 출력용 문자열로 포맷한다.
pub(crate) fn format_services(
    entries: &[ServiceEntry],
    chain_id: u64,
    all_networks: bool,
    lang: Lang,
) -> String {
    let mut out = Vec::new();
    let header = match (all_networks, lang) {
        (true, Lang::Ko) => format!("x402 서비스 목록 (전체 네트워크 · 기준일 {CATALOG_VERIFIED_AT})"),
        (true, Lang::En) => format!("x402 services (all networks · verified {CATALOG_VERIFIED_AT})"),
        (false, Lang::Ko) => format!(
            "x402 서비스 목록 ({} · 기준일 {CATALOG_VERIFIED_AT})",
            network_label(chain_id, lang)
        ),
        (false, Lang::En) => format!(
            "x402 services ({} · verified {CATALOG_VERIFIED_AT})",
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
            let mut meta = Vec::new();
            if !entry.approx_usdc.is_empty() {
                meta.push(format!("~{} USDC", entry.approx_usdc));
            }
            meta.push(entry.network.to_string());
            if entry.custom {
                meta.push(match lang {
                    Lang::Ko => "내 서비스".into(),
                    Lang::En => "custom".into(),
                });
            }
            out.push(format!(
                "[{}] {}  ({})",
                entry.category,
                entry.name,
                meta.join(" · ")
            ));
            if entry.method.is_empty() {
                out.push(format!("  {}", entry.url));
            } else {
                out.push(format!("  {} {}", entry.method, entry.url));
            }
            let summary = match lang {
                Lang::Ko => entry.summary_ko.as_ref(),
                Lang::En => entry.summary_en.as_ref(),
            };
            if !summary.is_empty() {
                out.push(format!("  {summary}"));
            }
            if let Some(body) = entry.sample_body.as_deref() {
                out.push(format!("  body  {body}"));
            }
        }
    }

    out.push(String::new());
    out.push(
        match lang {
            Lang::Ko => NOTICE_KO,
            Lang::En => SERVICES_NOTICE,
        }
        .into(),
    );
    out.join("\n")
}
