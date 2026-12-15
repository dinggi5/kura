// Kura MCP 어댑터(stdio).
// 읽기 전용 도구(get_wallet_status·get_balances·get_history·lookup_agent)와
// GUI 파일 IPC 승인을 거치는 결제 도구(request_payment·x402_fetch)를 제공한다.
// 보안 불변식: 비밀번호·개인키는 MCP에 노출되지 않으며 서명·전송·한도·긴급잠금은 GUI 앱이 강제한다.

use kura_mcp::fetch::FetchRequest;
use kura_mcp::flow::{self, X402Result};
use kura_mcp::{erc8004, payment, wallet};

use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Content, Implementation, ServerCapabilities, ServerInfo},
    tool, tool_handler, tool_router,
    transport::stdio,
    ErrorData as McpError, ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone)]
struct WalletServer {
    tool_router: ToolRouter<WalletServer>,
}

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
struct HistoryArgs {
    /// How many recent entries to return (default 20, max 200).
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PayArgs {
    /// Recipient address (42 characters, starting with 0x).
    to: String,
    /// Amount as a decimal string, for example "1.5".
    amount: String,
    /// Token: "USDC" (default) or "ETH".
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    token: Option<String>,
    /// What the payment is for — the user reads this in the approval window, so fill it in.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    memo: Option<String>,
    /// Optional: the recipient's ERC-8004 agent number, if you know it from the service's own
    /// documentation or agent card. The wallet reads that agent's on-chain record and tells the
    /// user whether the address you are paying is the one registered for that agent. A mismatch
    /// is the useful part — a match is not proof of anything, since anyone can register.
    /// Leave it out if you don't know it; a wrong number just produces a "no such agent" note.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    agent_id: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct X402Args {
    /// URL of the paid resource to fetch (http/https).
    url: String,
    /// HTTP method: GET (default), POST, PUT, PATCH or DELETE. Many paid APIs (search, image
    /// generation) take POST with a JSON body. The paid retry uses the same method.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    method: Option<String>,
    /// Extra request headers as a JSON object of name → value. Payment headers, Host,
    /// Content-Length and connection headers are set by the wallet and are refused here.
    /// The paid retry sends the same headers.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    headers: Option<std::collections::BTreeMap<String, String>>,
    /// JSON object sent as the request body (not allowed with GET). Content-Type defaults to
    /// application/json. The paid retry sends exactly the same body.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    body: Option<serde_json::Map<String, serde_json::Value>>,
    /// What the payment is for — the user reads this in the approval window, so fill it in.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    memo: Option<String>,
    /// Optional: the seller's ERC-8004 agent number, if you know it from the service's own
    /// documentation or agent card. The wallet then reads that agent's on-chain record and shows
    /// the user whether the payment address and the resource domain match what is registered.
    /// Leave it out if you don't know it — a wrong number just produces a "no such agent" note.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    agent_id: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AgentArgs {
    /// The agent's ERC-8004 number (agentId — the Identity Registry NFT token id).
    agent_id: u64,
    /// Optional: an address to compare against the agent's registered wallet.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    pay_to: Option<String>,
    /// Optional: a resource URL whose domain is compared with the domain listed on-chain.
    #[serde(default)]
    #[schemars(transform = plain_optional)]
    resource: Option<String>,
}

/// JSON 직렬화 결과를 MCP 텍스트 콘텐츠로 감싼다.
fn json_result<T: serde::Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string_pretty(value).map_err(|e| {
        McpError::internal_error(format!("Couldn't serialize the result: {e}"), None)
    })?;
    Ok(CallToolResult::success(vec![Content::text(text)]))
}

/// 응답이 인라인 이미지면 MCP image content로 첨부한다(저장 경로는 JSON의 `saved_file`).
fn with_image(
    mut result: CallToolResult,
    outcome: &flow::X402Outcome,
) -> Result<CallToolResult, McpError> {
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    if let Some(img) = outcome.body().and_then(|b| b.image.as_ref()) {
        result
            .content
            .push(Content::image(B64.encode(&img.data), img.mime.clone()));
    }
    Ok(result)
}

#[tool_router]
impl WalletServer {
    fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        title = "Wallet status",
        description = "Returns the wallet's state, active account, and active Base network. state is encrypted (normal), legacy, or none. \
        address is the ACTIVE account's address; accounts lists every account in the wallet (index, address, \
        label) and account is the active index. chain_id and network identify the active Base network (8453/base or 84532/base-sepolia); \
        legacy_arc_fallback is true when saved settings still reference retired Arc so Kura safely fell back to Base Sepolia. \
        Balances, history, and payment requests all use the active account, and only the user can switch accounts or networks in the wallet app. No password needed — read only.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_wallet_status(&self) -> Result<CallToolResult, McpError> {
        let status = wallet::wallet_status().map_err(|e| McpError::internal_error(e, None))?;
        json_result(&status)
    }

    #[tool(
        title = "Balances",
        description = "Reads the active account's USDC (for payments) and ETH (for gas) balances on the active Base network (Base mainnet or Base Sepolia, per the user's setting). Errors if there is no wallet.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    async fn get_balances(&self) -> Result<CallToolResult, McpError> {
        let status = wallet::wallet_status().map_err(|e| McpError::internal_error(e, None))?;
        let addr = status
            .address
            .ok_or_else(|| McpError::internal_error("There is no wallet yet", None))?;
        let balances = wallet::get_balances(&addr)
            .await
            .map_err(|e| McpError::internal_error(e, None))?;
        json_result(&balances)
    }

    #[tool(
        title = "History",
        description = "Returns the active account's recent transaction attempts, newest first. status is one of sent, blocked, failed, \
        signed (x402 signed, awaiting settlement), settled (x402 settled, settle_tx is the settlement tx), \
        settle_failed, unknown (a signed transaction was submitted but the wallet couldn't confirm the \
        chain received it — detail is its tx hash; it may have gone through, so never resend on the strength \
        of this entry alone; the wallet app later rechecks it on-chain and turns it into sent or reverted), \
        reverted (mined but reverted on-chain — no money moved, only gas), expired (an x402 signature that was \
        never used before it expired — no money moved), or received (money that came in — to is the sender, detail the tx hash; both are \
        empty for ETH a contract sent; found on-chain by the wallet app while it runs, back to 90 days). \
        Use limit to cap how many come back (default 20).",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_history(
        &self,
        Parameters(args): Parameters<HistoryArgs>,
    ) -> Result<CallToolResult, McpError> {
        let list = wallet::read_history(args.limit.unwrap_or(20));
        json_result(&list)
    }

    #[tool(
        title = "Request a payment",
        description = "Asks the user to make a payment. The wallet app opens an approval window, and the \
        payment is only sent once the user approves it with their password (it waits up to 5 minutes). The one \
        exception is autopay, which the user turns on themselves — only then can a payment be approved \
        automatically, and only within an unlocked session, a small limit, and a trusted address. \
        Arguments: to (recipient address), amount (decimal string), token (USDC by default, or ETH), memo \
        (what the payment is for — the user reads it to decide, so always fill it in), and optionally \
        agent_id (the recipient's ERC-8004 number, if a service told you one — the wallet then shows the \
        user whether the address matches that agent's registered wallet). Per-payment and daily \
        limits and the emergency lock are enforced by the app. Never send a password as an argument — the \
        user types it in the app. Returns: status, tx_hash, detail, and an explorer link. status is approved \
        (the chain accepted the transfer), rejected or failed (nothing was sent — safe to ask again), or \
        unknown: the user approved but the wallet couldn't confirm whether the transfer reached the chain \
        (tx_hash is set when known). unknown means it MAY have been sent — never ask again on your own; \
        tell the user and have them check the history or the tx.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    async fn request_payment(
        &self,
        Parameters(args): Parameters<PayArgs>,
    ) -> Result<CallToolResult, McpError> {
        let token = args.token.as_deref().unwrap_or("USDC");
        let out = flow::run_payment(
            token,
            args.to.trim(),
            args.amount.trim(),
            args.memo.as_deref().unwrap_or("").trim(),
            args.agent_id,
            // MCP 도구 호출은 단일 응답이라 대기 중 중간 알림을 보내지 않는다.
            || {},
        )
        .await
        .map_err(|e| McpError::internal_error(e, None))?;
        let mut body = serde_json::json!({
            "status": out.status,   // approved | rejected | failed
            "tx_hash": out.tx_hash,
            "detail": out.detail,
            "explorer": out.explorer,
        });
        // 대조 결과가 있을 때만 필드를 추가한다.
        if let Some(a) = out.agent {
            body["agent"] = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
        }
        if !out.agent_note.is_empty() {
            body["agent_note"] = serde_json::Value::String(out.agent_note);
        }
        json_result(&body)
    }

    #[tool(
        title = "Fetch a paid URL (x402)",
        description = "Calls an x402 paid API or URL. It sends the request first — GET by default, or the \
        given method (POST, PUT, PATCH, DELETE) with optional headers and a JSON object body; if the server \
        answers 402 Payment Required, it asks the user to approve the required payment (exact scheme, active \
        Base network USDC, settled by a facilitator via EIP-3009 — no ETH gas from this wallet) in the \
        wallet app, then sends the SAME request (same method, headers and body) again with the payment \
        header and returns the content. If no payment is required (no 402), it just returns the response. \
        Redirects are not followed once a payment header is attached (nor at all when method, headers or \
        body are given) — a redirect comes back as an error with the new address. Text and JSON come back \
        in `body`. Binary responses (images, PDF, audio) are saved to a file whose path is in `saved_file` \
        (with `content_type`); a PNG/JPEG/GIF/WebP image up to 3 MB is also attached as an image. Text \
        longer than 100,000 characters is cut in `body` and kept whole in `saved_file`. If saving takes too \
        long (macOS asking for Downloads access), the result comes back first and `saving_file` names where \
        the file will appear. Approval works exactly as in request_payment (password by default; automatic \
        only when the user has turned autopay on), and the app enforces per-payment and daily limits and \
        the emergency lock. Never send a password as an argument. Arguments: url (required), method, \
        headers, body (JSON object), memo (what the payment is for — the user reads it to decide), \
        agent_id. Returns: payment, paid, status, http_status, body, and amount/pay_to/settlement when \
        paid, plus `settlement_tx`/`settlement_explorer` carrying the transaction the seller reports in its \
        receipt (the seller's word, not checked on-chain by the wallet). IMPORTANT — decide on `payment`, \
        which says where the money is: \"none\" = nothing was paid, trying again is safe (declined or no \
        402); \"confirmed\" = the payment settled; \"unknown\" = it MAY have been settled (status unknown \
        after sending the signed authorization, or settlement_failed, where the server's refusal doesn't \
        prove the facilitator didn't settle). For confirmed and unknown without content, asking again can \
        pay a second time — stop and tell the user so they can check the wallet history before retrying. \
        `paid` is kept for older callers and is simply payment != \"none\". Read `notice` when present, \
        and never retry on an HTTP status alone.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    async fn x402_fetch(
        &self,
        Parameters(args): Parameters<X402Args>,
    ) -> Result<CallToolResult, McpError> {
        // 전송 전에 method·headers·body를 검증한다.
        let headers: Vec<(String, String)> = args.headers.unwrap_or_default().into_iter().collect();
        let body = args.body.map(serde_json::Value::Object);
        let request = FetchRequest::build(args.method.as_deref(), &headers, body.as_ref())
            .map_err(|e| McpError::invalid_params(e, None))?;
        let out = flow::run_x402(args.url.trim(), &request, args.memo.as_deref(), args.agent_id)
            .await
            .map_err(|e| McpError::internal_error(e, None))?;
        let X402Result {
            outcome,
            agent,
            agent_note,
        } = out;
        // CLI와 동일한 JSON 형식을 사용한다.
        let mut body = outcome.to_json();
        // 대조 사실만 전달하고 안전 판정은 내리지 않는다.
        if let Some(a) = agent {
            body["agent"] = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
            body["agent_caution"] = serde_json::json!(CAUTION);
        }
        if !agent_note.is_empty() {
            body["agent_lookup_note"] = serde_json::json!(agent_note);
        }
        with_image(json_result(&body)?, &outcome)
    }

    #[tool(
        title = "Look up an agent (ERC-8004)",
        description = "Reads an agent's ERC-8004 record from the registry on the active network \
        (read-only, on-chain only — the wallet never fetches the agent's website). Give it agent_id, the \
        agent's number in the Identity Registry. Returns: registered, owner, wallet (the registered \
        agentWallet), token_uri and the uri_domain read from it, declared_name (what the record calls \
        itself), and feedback_clients (how many addresses left feedback). Pass pay_to and/or resource to \
        also get a comparison: whether the address equals the registered wallet and whether the resource's \
        domain equals the domain listed on-chain. IMPORTANT: registration is permissionless — anyone can \
        register any name, domain, or wallet, and anyone can leave feedback. Being registered is NOT proof \
        of safety. Only a mismatch is a strong signal, and only when the agent number came from a source \
        you trust (the service's own docs), not from the payment response itself.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    async fn lookup_agent(
        &self,
        Parameters(args): Parameters<AgentArgs>,
    ) -> Result<CallToolResult, McpError> {
        if !erc8004::lookup_enabled() {
            return Err(McpError::internal_error(
                "The user has turned agent identity lookup off in the wallet settings. Ask them to \
                 turn it back on (Settings → Network) if they want it.",
                None,
            ));
        }
        let rec = erc8004::lookup(args.agent_id)
            .await
            .map_err(|e| McpError::internal_error(e, None))?;
        let mut body = serde_json::to_value(&rec).unwrap_or(serde_json::Value::Null);
        let pay_to = args.pay_to.unwrap_or_default();
        let resource = args.resource.unwrap_or_default();
        if !pay_to.trim().is_empty() || !resource.trim().is_empty() {
            let trust = erc8004::trust_from(&rec, pay_to.trim(), resource.trim());
            body["comparison"] = serde_json::to_value(trust).unwrap_or(serde_json::Value::Null);
        }
        body["caution"] = serde_json::json!(CAUTION);
        json_result(&body)
    }
}

/// ERC-8004 조회 결과에 항상 첨부하는 경고(무허가 등록이므로 등록 자체가 안전을 증명하지 않음).
const CAUTION: &str = "ERC-8004 registration is permissionless: anyone can register any name, \
domain, or wallet, and anyone can leave feedback. Registration is not proof of safety — treat \
these as claims. A mismatch is meaningful; a match only means the claim is self-consistent.";

#[tool_handler]
impl ServerHandler for WalletServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            instructions: Some(
                "Kura — a local Ethereum wallet for AI agents on Base (mainnet or Base Sepolia testnet, per the \
                 user's setting; on Base mainnet the funds are real). The wallet can hold several accounts from one \
                 seed; every tool works on the active one, and only the user can switch accounts, in the app.\n\n\
                 Reading is free: get_wallet_status, get_balances, get_history and lookup_agent never move \
                 money and need no approval. Check get_balances before paying — USDC is used for payments and \
                 ETH covers gas for on-chain transfers (x402 signatures are settled by the facilitator without ETH gas).\n\n\
                 Paying: request_payment sends to an address; x402_fetch calls a URL or API (GET, or POST etc. \
                 with a JSON body) and pays only if the server answers 402. Either way the wallet app opens an approval window, and by default a \
                 human approves with their password (it waits up to 5 minutes). Only when the user has turned \
                 autopay on can a payment go through by itself — within an unlocked session, a small limit, \
                 and a trusted address — and even then the same payment again (same token, recipient and \
                 amount) within 10 minutes goes to the human. Never ask for or accept a password in chat or \
                 over MCP.\n\n\
                 The rule that matters most: when a result says the money MAY have moved — status unknown, \
                 or an x402 payment of \"confirmed\" or \"unknown\" that came back without content — do not \
                 pay again on your own. Tell the user and show any tx hash. The app rechecks such payments \
                 on-chain, and get_history later shows how each one ended.\n\n\
                 lookup_agent reads an ERC-8004 record on-chain; registration there is permissionless, so a \
                 record is a claim, not proof of safety.\n\n\
                 What x402_fetch can do — examples, not endorsements; check each seller's own docs for the current \
                 endpoint, price and network, and that the network matches the user's setting (many take \
                 Base mainnet USDC): web search for sources, e.g. Exa (POST https://api.exa.ai/search with a \
                 body like {\"query\": \"...\"}; see exa.ai/docs/reference/x402-guide); image generation, e.g. \
                 AiSpace (x402.aispace.bot) — the image comes back as a file in saved_file and, when small, as an \
                 attached image."
                    .into(),
            ),
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            // SDK 기본 이름 대신 서버 이름과 버전을 명시한다.
            server_info: Implementation {
                name: "kura".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if kura_mcp::chain::fell_back_from_legacy_arc() {
        eprintln!(
            "[kura] Arc 네트워크 지원이 종료되어 안전을 위해 Base Sepolia(테스트넷)로 동작합니다. 지갑 앱 설정에서 Base 네트워크를 선택해 저장하세요."
        );
    }
    let service = WalletServer::new().serve(stdio()).await?;

    // GUI가 연결 상태를 표시할 수 있도록 클라이언트 이름으로 하트비트를 주기적으로 갱신하고 종료 시 제거한다.
    let client = service
        .peer_info()
        .map(|i| i.client_info.name.clone())
        .unwrap_or_default();
    let beat = tokio::spawn(async move {
        loop {
            let _ = payment::write_mcp_heartbeat(&client);
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    service.waiting().await?;
    beat.abort();
    payment::clear_mcp_heartbeat();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AgentArgs, HistoryArgs, PayArgs, X402Args};
    use rmcp::handler::server::common::schema_for_type;

    /// rmcp의 `schema_for_type` 결과에서 선택 인자에 `required`·`default: null`·`nullable`·배열 `type`이 없는지 검증한다.
    fn assert_optional_is_plain<T: schemars::JsonSchema + std::any::Any>(
        tool: &str,
        optional: &[&str],
    ) {
        let schema = schema_for_type::<T>();
        let props = schema
            .get("properties")
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| panic!("{tool}: properties 가 없다"));
        let required: Vec<&str> = schema
            .get("required")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();

        for field in optional {
            let p = props
                .get(*field)
                .unwrap_or_else(|| panic!("{tool}: 선택 인자 {field} 가 스키마에 없다"));
            assert!(
                !required.contains(field),
                "{tool}.{field}: 선택 인자가 required 에 들어갔다 — 빼먹은 #[serde(default)]?"
            );
            // 명시적 비-null 기본값은 허용하고 `default: null`만 금지한다.
            assert!(
                !p.get("default").is_some_and(serde_json::Value::is_null),
                "{tool}.{field}: default 가 null 이다 — 타입엔 null 이 없는데 기본값이 null 이면 \
                 엄격한 클라이언트가 이 필드를 필수로 다룬다"
            );
            assert!(
                p.get("nullable").is_none(),
                "{tool}.{field}: OpenAPI 방언 nullable 이 남아 있다 — #[schemars(with)] 를 빼먹었나"
            );
            assert!(
                p.get("type").map(serde_json::Value::is_string) == Some(true),
                "{tool}.{field}: type 이 단일 문자열이 아니다({:?})",
                p.get("type")
            );
        }
    }

    // 모든 도구의 선택 인자가 단일 타입이며 `required`에서 제외되는지 검증한다.
    #[test]
    fn optional_args_are_plain_in_generated_schema() {
        assert_optional_is_plain::<HistoryArgs>("get_history", &["limit"]);
        assert_optional_is_plain::<PayArgs>("request_payment", &["token", "memo", "agent_id"]);
        assert_optional_is_plain::<X402Args>(
            "x402_fetch",
            &["method", "headers", "body", "memo", "agent_id"],
        );
        assert_optional_is_plain::<AgentArgs>("lookup_agent", &["pay_to", "resource"]);
    }

    /// 선택 인자는 키 누락과 명시적 `null` 모두 `None`으로 역직렬화되어야 한다.
    #[test]
    fn optional_args_accept_missing_and_null() {
        let bare: PayArgs = serde_json::from_str(r#"{"to":"0xabc","amount":"1.5"}"#).unwrap();
        assert!(bare.token.is_none() && bare.memo.is_none() && bare.agent_id.is_none());

        let nulls: PayArgs = serde_json::from_str(
            r#"{"to":"0xabc","amount":"1.5","token":null,"memo":null,"agent_id":null}"#,
        )
        .unwrap();
        assert!(nulls.token.is_none() && nulls.memo.is_none() && nulls.agent_id.is_none());

        let full: PayArgs =
            serde_json::from_str(r#"{"to":"0xabc","amount":"1.5","agent_id":7}"#).unwrap();
        assert_eq!(full.agent_id, Some(7));

        let h: HistoryArgs = serde_json::from_str("{}").unwrap();
        assert!(h.limit.is_none());
        let x: X402Args = serde_json::from_str(r#"{"url":"https://e.com"}"#).unwrap();
        assert!(x.memo.is_none() && x.agent_id.is_none());
        assert!(x.method.is_none() && x.headers.is_none() && x.body.is_none());
        let x: X402Args = serde_json::from_str(
            r#"{"url":"https://e.com","method":"POST","headers":{"x-a":"1"},"body":{"query":"q"}}"#,
        )
        .unwrap();
        assert_eq!(x.method.as_deref(), Some("POST"));
        assert_eq!(x.headers.unwrap()["x-a"], "1");
        assert_eq!(x.body.unwrap()["query"], "q");
        let a: AgentArgs = serde_json::from_str(r#"{"agent_id":1}"#).unwrap();
        assert!(a.pay_to.is_none() && a.resource.is_none());
    }

    /// 필수 인자가 `required`에 유지되는지 검증한다.
    #[test]
    fn required_args_stay_required() {
        for (tool, schema, want) in [
            (
                "request_payment",
                schema_for_type::<PayArgs>(),
                vec!["to", "amount"],
            ),
            ("x402_fetch", schema_for_type::<X402Args>(), vec!["url"]),
            (
                "lookup_agent",
                schema_for_type::<AgentArgs>(),
                vec!["agent_id"],
            ),
        ] {
            let required: Vec<&str> = schema
                .get("required")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            for field in want {
                assert!(
                    required.contains(&field),
                    "{tool}: 필수 인자 {field} 가 required 에서 빠졌다"
                );
            }
        }
    }
}
