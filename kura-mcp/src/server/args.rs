// MCP 도구 입력 인자 스키마 정의.
// 선택 인자가 JSON Schema 2020-12 클라이언트에서 필수로 오인되지 않도록 `plain_optional` 변환을 적용한다.

use schemars::JsonSchema;
use serde::Deserialize;

/// 선택 인자 스키마에서 null 표현을 제거한다.
///
/// rmcp의 `AddNullable` 변환은 `Option<T>`의 `["T", "null"]`을 OpenAPI 방언(`nullable: true`)으로 바꾼다.
/// JSON Schema 2020-12 클라이언트가 `nullable`을 무시하면 비-null 타입에 `default: null`만 남아 필수로 오인된다.
/// `#[schemars(with = "T")]`는 `Option`을 감춰 `required`로 올리므로 `#[schemars(transform = plain_optional)]`을 사용한다.
/// 새 선택 인자에도 이 속성을 붙여야 한다(`optional_args_are_plain_in_generated_schema`로 검증).
fn plain_optional(schema: &mut schemars::Schema) {
    let Some(obj) = schema.as_object_mut() else {
        return;
    };

    // `default: null`만 제거하고, 명시적 비-null 기본값은 유지한다.
    if obj.get("default").is_some_and(serde_json::Value::is_null) {
        obj.remove("default");
    }

    // `"type": ["T", "null"]`에서 `"null"`을 제거하고 단일 원소면 문자열로 축약한다.
    if let Some(ty) = obj.get_mut("type") {
        if let Some(arr) = ty.as_array() {
            let mut kept: Vec<serde_json::Value> =
                arr.iter().filter(|v| *v != "null").cloned().collect();
            // null 단독 타입은 비우면 무제한 타입이 되므로 건드리지 않는다.
            if !kept.is_empty() && kept.len() < arr.len() {
                *ty = if kept.len() == 1 {
                    kept.remove(0)
                } else {
                    serde_json::Value::Array(kept)
                };
            }
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct HistoryArgs {
    /// How many recent entries to return (default 20, max 200).
    #[serde(default)]
    #[schemars(transform = plain_optional, range(max = 200))]
    pub(super) limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ListServicesArgs {
    /// Optional category filter: search, crawl, llm, image, storage, data, or a custom category added by the user.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) category: Option<String>,
    /// Optional: true lists examples across all supported Base networks instead of only the active network.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) all_networks: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct PayArgs {
    /// Recipient address (42 characters, starting with 0x).
    pub(super) to: String,
    /// Amount as a decimal string, for example "1.5".
    pub(super) amount: String,
    /// Token: "USDC" (default) or "ETH".
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) token: Option<String>,
    /// What the payment is for — the user reads this in the approval window, so fill it in.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) memo: Option<String>,
    /// Optional: the recipient's ERC-8004 agent number, if you know it from the service's own
    /// documentation or agent card. The wallet reads that agent's on-chain record and tells the
    /// user whether the address you are paying is the one registered for that agent. A mismatch
    /// is the useful part — a match is not proof of anything, since anyone can register.
    /// Leave it out if you don't know it; a wrong number just produces a "no such agent" note.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) agent_id: Option<u64>,
    /// Optional: a short name (up to 64 characters) that groups several payments into one task.
    /// Use the same name on every payment for that task.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) project: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct X402Args {
    /// URL of the paid resource to fetch (http/https).
    pub(super) url: String,
    /// HTTP method: GET (default), POST, PUT, PATCH or DELETE. Many paid APIs (search, image
    /// generation) take POST with a JSON body. The paid retry uses the same method.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) method: Option<String>,
    /// Extra request headers as a JSON object of name → value. Payment headers, Host,
    /// Content-Length and connection headers are set by the wallet and are refused here.
    /// The paid retry sends the same headers.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) headers: Option<std::collections::BTreeMap<String, String>>,
    /// JSON object sent as the request body (not allowed with GET). Content-Type defaults to
    /// application/json. The paid retry sends exactly the same body.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) body: Option<serde_json::Map<String, serde_json::Value>>,
    /// What the payment is for — the user reads this in the approval window, so fill it in.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) memo: Option<String>,
    /// Optional: the seller's ERC-8004 agent number, if you know it from the service's own
    /// documentation or agent card. The wallet then reads that agent's on-chain record and shows
    /// the user whether the payment address and the resource domain match what is registered.
    /// Leave it out if you don't know it — a wrong number just produces a "no such agent" note.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) agent_id: Option<u64>,
    /// Optional: a short name (up to 64 characters) that groups several payments into one task.
    /// If the user opens a project budget, the next payments with the same name to the same
    /// seller are approved automatically within that budget.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) project: Option<String>,
    /// Optional: true skips the wallet's copy of an earlier paid response and buys it again.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) fresh: Option<bool>,
}

/// 앞뒤 공백을 덜어낸 프로젝트 이름(없으면 빈 문자열)을 공용 규칙으로 검사한다.
pub(super) fn project_arg(raw: Option<String>) -> Result<String, String> {
    let project = raw
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    kura_mcp::payment::check_project(&project).map(|()| project)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct AgentArgs {
    /// The agent's ERC-8004 number (agentId — the Identity Registry NFT token id).
    pub(super) agent_id: u64,
    /// Optional: an address to compare against the agent's registered wallet.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) pay_to: Option<String>,
    /// Optional: a resource URL whose domain is compared with the domain listed on-chain.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pub(super) resource: Option<String>,
}
