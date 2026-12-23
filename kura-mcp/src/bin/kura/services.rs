// `kura services` 하위 명령의 필터링·JSON 위임·한/영 터미널 출력 포맷터.
// `--json` 출력은 MCP `list_services`와 `kura_mcp::catalog`의 단일 응답 계약을 공유한다.

use kura_mcp::catalog::{services_response_from, ServicesResponse, SERVICES_NOTICE};
use kura_mcp::chain::ChainConfig;
use kura_mcp::i18n::Lang;
use kura_mcp::policy::{
    filter_catalog_services, ServiceEntry, BASE_MAINNET_ID, BASE_SEPOLIA_ID, CATALOG_CATEGORIES,
    CATALOG_VERIFIED_AT,
};

const NOTICE_KO: &str = "안내: 예시 목록이며 자동 신뢰·자동 승인 대상이 아닙니다. 최신 가격과 조건은 402 응답과 승인 창에서 확인하십시오.";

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

/// `kura services --json` 출력 구조체를 MCP `list_services`와 동일한 스키마로 생성한다.
pub(crate) fn services_json(
    entries: &[&'static ServiceEntry],
    chain: ChainConfig,
    all_networks: bool,
) -> ServicesResponse<'static> {
    services_response_from(entries, chain, all_networks)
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
            Lang::En => SERVICES_NOTICE,
        }
        .into(),
    );
    out.join("\n")
}
