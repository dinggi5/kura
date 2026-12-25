// 검증된 x402 예시 서비스 정적 카탈로그(오프라인, 외부 HTTP 요청 없음).
// GUI(src-tauri)·MCP(list_services)·CLI(kura services)가 동일한 단일 정본을 읽는다.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::{BASE_MAINNET_ID, BASE_SEPOLIA_ID};

/// 정적 카탈로그의 라이브 HTTP 402 검증 기준일(YYYY-MM-DD).
pub const CATALOG_VERIFIED_AT: &str = "2026-12-23";

/// 정적 카탈로그에서 지원하는 서비스 카테고리 목록.
pub const CATALOG_CATEGORIES: &[&str] = &[
    "search", "crawl", "llm", "image", "storage", "data", "test",
];

/// 검증된 x402 예시 서비스 항목.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ServiceEntry {
    pub id: Cow<'static, str>,
    pub name: Cow<'static, str>,
    pub category: Cow<'static, str>,
    pub chain_id: u64,
    pub network: Cow<'static, str>,
    pub origin: Cow<'static, str>,
    pub method: Cow<'static, str>,
    pub url: Cow<'static, str>,
    pub approx_usdc: Cow<'static, str>,
    pub sample_body: Option<Cow<'static, str>>,
    pub docs_url: Cow<'static, str>,
    pub summary_ko: Cow<'static, str>,
    pub summary_en: Cow<'static, str>,
    pub note_ko: Cow<'static, str>,
    pub note_en: Cow<'static, str>,
    #[serde(default)]
    pub custom: bool,
}

impl ServiceEntry {
    /// `sample_body` 문자열을 파싱된 JSON 객체(`serde_json::Value::Object`)로 반환한다.
    pub fn sample_body_json(&self) -> Option<serde_json::Value> {
        self.sample_body
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .filter(serde_json::Value::is_object)
    }
}

const SERVICES: &[ServiceEntry] = &[
    ServiceEntry {
        id: Cow::Borrowed("exa-search"),
        name: Cow::Borrowed("Exa Search"),
        category: Cow::Borrowed("search"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://api.exa.ai"),
        method: Cow::Borrowed("POST"),
        url: Cow::Borrowed("https://api.exa.ai/search"),
        approx_usdc: Cow::Borrowed("0.007"),
        sample_body: Some(Cow::Borrowed(
            r#"{"query":"latest Base x402 ecosystem updates","numResults":3}"#,
        )),
        docs_url: Cow::Borrowed("https://exa.ai/docs/reference/x402-guide"),
        summary_ko: Cow::Borrowed("신경망 웹 검색으로 최신 자료와 출처를 찾습니다."),
        summary_en: Cow::Borrowed("Neural web search for recent sources and links."),
        note_ko: Cow::Borrowed(
            "결과 수에 따라 금액이 달라질 수 있으며 최신 가격은 402 응답을 확인하십시오.",
        ),
        note_en: Cow::Borrowed(
            "Price varies by result count; confirm the current amount in the 402 response.",
        ),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("exa-contents"),
        name: Cow::Borrowed("Exa Contents"),
        category: Cow::Borrowed("crawl"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://api.exa.ai"),
        method: Cow::Borrowed("POST"),
        url: Cow::Borrowed("https://api.exa.ai/contents"),
        approx_usdc: Cow::Borrowed("0.001"),
        sample_body: Some(Cow::Borrowed(r#"{"urls":["https://www.x402.org"]}"#)),
        docs_url: Cow::Borrowed("https://exa.ai/docs/reference/x402-guide"),
        summary_ko: Cow::Borrowed("지정한 웹페이지 URL의 본문 텍스트를 추출합니다."),
        summary_en: Cow::Borrowed("Extracts clean page text from one or more URLs."),
        note_ko: Cow::Borrowed(
            "URL 수와 옵션에 따라 금액이 달라지며 최신 가격은 402 응답을 확인하십시오.",
        ),
        note_en: Cow::Borrowed(
            "Price scales with URL count and options; confirm the current amount in the 402 response.",
        ),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("blockrun-chat"),
        name: Cow::Borrowed("BlockRun"),
        category: Cow::Borrowed("llm"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://blockrun.ai"),
        method: Cow::Borrowed("POST"),
        url: Cow::Borrowed("https://blockrun.ai/api/v1/chat/completions"),
        approx_usdc: Cow::Borrowed("0.006"),
        sample_body: Some(Cow::Borrowed(
            r#"{"model":"openai/gpt-4o-mini","messages":[{"role":"user","content":"Explain x402 in one sentence."}]}"#,
        )),
        docs_url: Cow::Borrowed("https://blockrun.ai"),
        summary_ko: Cow::Borrowed("API 키 없이 OpenAI 호환 형식으로 LLM 응답을 요청합니다."),
        summary_en: Cow::Borrowed(
            "OpenAI-compatible LLM chat completions paid per request without an API key.",
        ),
        note_ko: Cow::Borrowed(
            "모델과 토큰 길이에 따라 금액이 달라지며 최신 가격은 402 응답을 확인하십시오.",
        ),
        note_en: Cow::Borrowed(
            "Price depends on model and token length; confirm the current amount in the 402 response.",
        ),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("aispace-image"),
        name: Cow::Borrowed("AiSpace Venice"),
        category: Cow::Borrowed("image"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://x402.aispace.bot"),
        method: Cow::Borrowed("POST"),
        url: Cow::Borrowed("https://x402.aispace.bot/api/v1/image/generate/flux-2-pro"),
        approx_usdc: Cow::Borrowed("0.015"),
        sample_body: Some(Cow::Borrowed(
            r#"{"prompt":"minimal monochrome ceramic vase on stone desk","return_binary":true}"#,
        )),
        docs_url: Cow::Borrowed("https://x402.aispace.bot"),
        summary_ko: Cow::Borrowed("프롬프트로 이미지를 생성해 파일로 내려받습니다."),
        summary_en: Cow::Borrowed("Generates an image from a prompt and returns the binary file."),
        note_ko: Cow::Borrowed(
            "이미지는 다운로드 안 Kura 폴더에 저장되며 작으면 AI도 바로 봅니다.",
        ),
        note_en: Cow::Borrowed(
            "Images are saved to a Kura folder in Downloads; small ones are also attached for the AI.",
        ),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("pinata-ipfs"),
        name: Cow::Borrowed("Pinata IPFS"),
        category: Cow::Borrowed("storage"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://402.pinata.cloud"),
        method: Cow::Borrowed("POST"),
        url: Cow::Borrowed("https://402.pinata.cloud/v1/pin/public"),
        approx_usdc: Cow::Borrowed("0.001"),
        sample_body: Some(Cow::Borrowed(r#"{"fileSize":1024}"#)),
        docs_url: Cow::Borrowed("https://402.pinata.cloud"),
        summary_ko: Cow::Borrowed("공개 IPFS 업로드를 위한 선결제 업로드 URL을 발급받습니다."),
        summary_en: Cow::Borrowed(
            "Purchases a presigned upload URL for pinning public files to IPFS.",
        ),
        note_ko: Cow::Borrowed(
            "파일 크기에 따라 금액이 달라지며 1단계에서 업로드 URL을 받아 파일을 올립니다.",
        ),
        note_en: Cow::Borrowed(
            "Price scales with file size; step one returns a presigned upload URL.",
        ),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("weatherxm-current"),
        name: Cow::Borrowed("WeatherXM"),
        category: Cow::Borrowed("data"),
        chain_id: BASE_MAINNET_ID,
        network: Cow::Borrowed("base"),
        origin: Cow::Borrowed("https://agent.weatherxm.com"),
        method: Cow::Borrowed("GET"),
        url: Cow::Borrowed("https://agent.weatherxm.com/api/current?lat=37.5665&lon=126.9780"),
        approx_usdc: Cow::Borrowed("0.005"),
        sample_body: None,
        docs_url: Cow::Borrowed("https://weatherxm.com"),
        summary_ko: Cow::Borrowed("지정한 위도·경도 주변 관측소의 실시간 기상 데이터를 조회합니다."),
        summary_en: Cow::Borrowed(
            "Fetches live local weather station data for a latitude and longitude.",
        ),
        note_ko: Cow::Borrowed("lat·lon 쿼리를 원하는 좌표로 바꿔 GET 요청으로 호출합니다."),
        note_en: Cow::Borrowed("Change the lat and lon query parameters for any location (GET request)."),
        custom: false,
    },
    ServiceEntry {
        id: Cow::Borrowed("weatherxm-testnet"),
        name: Cow::Borrowed("WeatherXM Testnet"),
        category: Cow::Borrowed("test"),
        chain_id: BASE_SEPOLIA_ID,
        network: Cow::Borrowed("base-sepolia"),
        origin: Cow::Borrowed("https://agent-testnet.weatherxm.com"),
        method: Cow::Borrowed("GET"),
        url: Cow::Borrowed(
            "https://agent-testnet.weatherxm.com/api/current?lat=37.5665&lon=126.9780",
        ),
        approx_usdc: Cow::Borrowed("0.005"),
        sample_body: None,
        docs_url: Cow::Borrowed("https://weatherxm.com"),
        summary_ko: Cow::Borrowed(
            "Base Sepolia 테스트넷 USDC로 x402 결제를 연습하는 실시간 기상 API입니다.",
        ),
        summary_en: Cow::Borrowed(
            "Live weather API on Base Sepolia testnet for practicing x402 payments with test USDC.",
        ),
        note_ko: Cow::Borrowed(
            "실제 자금이 나가지 않는 테스트넷 전용 예시입니다. Faucet으로 테스트 USDC를 받은 뒤 시도하십시오.",
        ),
        note_en: Cow::Borrowed(
            "Testnet-only example using no real funds. Grab test USDC from a faucet first.",
        ),
        custom: false,
    },
];

/// 오프라인 정적 x402 카탈로그 전체를 반환한다.
pub fn catalog_services() -> &'static [ServiceEntry] {
    SERVICES
}

/// 카테고리와 체인 ID로 임의의 `ServiceEntry` 목록을 필터링한다.
/// 카테고리는 앞뒤 공백을 제거하고 대소문자를 무시해 비교하며, 알 수 없는 값이면 오류를 반환한다.
pub fn filter_service_entries(
    entries: &[ServiceEntry],
    category: Option<&str>,
    chain_id: Option<u64>,
) -> Result<Vec<ServiceEntry>, String> {
    let normalized_cat = match category.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            if !CATALOG_CATEGORIES.contains(&lower.as_str()) {
                return Err(format!(
                    "Unknown category {raw:?}. Supported categories: {}",
                    CATALOG_CATEGORIES.join(", ")
                ));
            }
            Some(lower)
        }
        None => None,
    };

    Ok(entries
        .iter()
        .filter(|entry| {
            normalized_cat.as_deref().is_none_or(|c| {
                if c == "test" {
                    entry.category == "test" || entry.chain_id == BASE_SEPOLIA_ID
                } else {
                    entry.category == c
                }
            }) && chain_id.is_none_or(|id| entry.chain_id == id)
        })
        .cloned()
        .collect())
}

/// 카테고리와 체인 ID로 정적 x402 카탈로그를 필터링한다.
/// 카테고리는 앞뒤 공백을 제거하고 대소문자를 무시해 비교하며, 알 수 없는 값이면 오류를 반환한다.
pub fn filter_catalog_services(
    category: Option<&str>,
    chain_id: Option<u64>,
) -> Result<Vec<&'static ServiceEntry>, String> {
    let normalized_cat = match category.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let lower = raw.to_ascii_lowercase();
            if !CATALOG_CATEGORIES.contains(&lower.as_str()) {
                return Err(format!(
                    "Unknown category {raw:?}. Supported categories: {}",
                    CATALOG_CATEGORIES.join(", ")
                ));
            }
            Some(lower)
        }
        None => None,
    };

    Ok(catalog_services()
        .iter()
        .filter(|entry| {
            normalized_cat
                .as_deref()
                .is_none_or(|c| entry.category == c)
                && chain_id.is_none_or(|id| entry.chain_id == id)
        })
        .collect())
}
