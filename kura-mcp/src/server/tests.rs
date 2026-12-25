// MCP 도구 입력 인자 스키마·역직렬화 단위 테스트.

use super::args::{AgentArgs, HistoryArgs, ListServicesArgs, PayArgs, X402Args};
use super::{clamp_history_limit, WalletServer, MAX_HISTORY_LIMIT};
use rmcp::{handler::server::common::schema_for_type, ServerHandler};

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
    assert_optional_is_plain::<ListServicesArgs>("list_services", &["category", "all_networks"]);
    assert_optional_is_plain::<PayArgs>(
        "request_payment",
        &["token", "memo", "agent_id", "project"],
    );
    assert_optional_is_plain::<X402Args>(
        "x402_fetch",
        &[
            "method", "headers", "body", "memo", "agent_id", "project", "fresh",
        ],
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
    let ls: ListServicesArgs = serde_json::from_str("{}").unwrap();
    assert!(ls.category.is_none() && ls.all_networks.is_none());
    let ls_nulls: ListServicesArgs =
        serde_json::from_str(r#"{"category":null,"all_networks":null}"#).unwrap();
    assert!(ls_nulls.category.is_none() && ls_nulls.all_networks.is_none());
    let ls_full: ListServicesArgs =
        serde_json::from_str(r#"{"category":"search","all_networks":true}"#).unwrap();
    assert_eq!(ls_full.category.as_deref(), Some("search"));
    assert_eq!(ls_full.all_networks, Some(true));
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

/// MCP `get_history`의 `limit`이 기본값(20)과 상한(200)으로 클램핑되는지 검증한다.
#[test]
fn history_limit_clamps_default_and_maximum() {
    assert_eq!(clamp_history_limit(None), 20);
    assert_eq!(clamp_history_limit(Some(0)), 0);
    assert_eq!(clamp_history_limit(Some(50)), 50);
    assert_eq!(clamp_history_limit(Some(200)), MAX_HISTORY_LIMIT);

    let over: HistoryArgs = serde_json::from_str(r#"{"limit":500}"#).unwrap();
    assert_eq!(clamp_history_limit(over.limit), MAX_HISTORY_LIMIT);
    assert_eq!(clamp_history_limit(Some(usize::MAX)), MAX_HISTORY_LIMIT);
}

/// `HistoryArgs.limit` 스키마와 `tools/list` 노출 스키마 모두 `maximum: 200`과 유효한 선택 인자 형식을 유지한다.
#[test]
fn history_schema_declares_maximum_200_in_type_and_tools_list() {
    let type_schema = serde_json::Value::Object((*schema_for_type::<HistoryArgs>()).clone());
    let type_limit = &type_schema["properties"]["limit"];
    assert_eq!(type_limit["type"], "integer", "{type_schema}");
    assert_eq!(type_limit["minimum"], 0, "{type_schema}");
    assert_eq!(type_limit["maximum"], 200, "{type_schema}");
    assert!(type_limit.get("nullable").is_none(), "{type_schema}");
    assert!(type_limit.get("default").is_none(), "{type_schema}");
    assert!(type_limit.get("anyOf").is_none(), "{type_schema}");
    assert!(type_limit.get("oneOf").is_none(), "{type_schema}");

    let server = WalletServer::new();
    let tools = server.tool_router.list_all();
    let history_tool = tools
        .iter()
        .find(|t| t.name == "get_history")
        .expect("get_history 도구가 tools/list에 있어야 한다");
    assert!(
        history_tool
            .description
            .as_deref()
            .is_some_and(|d| d.contains("max 200")),
        "{:?}",
        history_tool.description
    );
    let schema = serde_json::Value::Object((*history_tool.input_schema).clone());
    let limit = &schema["properties"]["limit"];
    assert_eq!(schema["type"], "object", "{schema}");
    assert_eq!(limit["type"], "integer", "{schema}");
    assert_eq!(limit["minimum"], 0, "{schema}");
    assert_eq!(limit["maximum"], 200, "{schema}");
    assert!(limit.get("nullable").is_none(), "{schema}");
    assert!(limit.get("default").is_none(), "{schema}");
    assert!(limit.get("anyOf").is_none(), "{schema}");
    assert!(limit.get("oneOf").is_none(), "{schema}");
    assert!(
        schema
            .get("required")
            .and_then(|v| v.as_array())
            .is_none_or(|r| !r.iter().any(|v| v == "limit")),
        "{schema}"
    );
}

/// `request_payment` 설명과 서버 `instructions`가 신뢰 주소 제한이 기본값(설정 변경 가능)임을 정확히 안내한다.
#[test]
fn autopay_descriptions_state_trusted_only_is_default_and_configurable() {
    let server = WalletServer::new();
    let tools = server.tool_router.list_all();
    let pay_desc = tools
        .iter()
        .find(|t| t.name == "request_payment")
        .and_then(|t| t.description.as_deref())
        .expect("request_payment 설명이 있어야 한다");
    assert!(
        pay_desc.contains("trusted addresses by default"),
        "{pay_desc}"
    );
    assert!(pay_desc.contains("change in Settings"), "{pay_desc}");
    assert!(
        !pay_desc.contains("and a trusted address."),
        "신뢰 주소 제한을 무조건 필수로 서술함: {pay_desc}"
    );

    let info = server.get_info();
    let instructions = info
        .instructions
        .as_deref()
        .expect("서버 instructions가 있어야 한다");
    assert!(
        instructions.contains("trusted addresses by default"),
        "{instructions}"
    );
    assert!(
        instructions.contains("change in Settings"),
        "{instructions}"
    );
    assert!(
        !instructions.contains("and a trusted address —"),
        "신뢰 주소 제한을 무조건 필수로 서술함: {instructions}"
    );
}

#[test]
fn x402_guidance_covers_content_and_canceled_authorizations() {
    let server = WalletServer::new();
    let tools = server.tool_router.list_all();
    let description = |name: &str| {
        tools
            .iter()
            .find(|tool| tool.name == name)
            .and_then(|tool| tool.description.as_deref())
            .unwrap()
    };
    let instructions = server.get_info().instructions.unwrap();
    for text in [description("x402_fetch"), instructions.as_str()] {
        assert!(text.contains("settlement_unverified"));
        assert!(text.contains("settlement_pending"));
        assert!(text.contains("non-2xx") && text.contains("settlement_tx"));
        assert!(text.contains("Never automatically pay again"));
        assert!(!text.contains("without content"));
    }
    for text in [description("get_history"), instructions.as_str()] {
        assert!(text.contains("canceled"));
    }
}

#[test]
fn unverified_and_pending_results_retain_image_files_and_agent() {
    use kura_mcp::erc8004::AgentTrust;
    use kura_mcp::fetch::{FetchedBody, InlineImage};
    use kura_mcp::flow::{X402Outcome, X402Result};
    use kura_mcp::x402::SettlementEvidence;
    use serde_json::{json, Value};

    let tx = format!("0x{}", "ab".repeat(32));
    for (http_status, evidence, status, hash) in [
        (
            200,
            SettlementEvidence::Unverified,
            "settlement_unverified",
            "",
        ),
        (
            200,
            SettlementEvidence::Pending { tx: tx.clone() },
            "settlement_pending",
            tx.as_str(),
        ),
        (
            402,
            SettlementEvidence::Pending { tx: tx.clone() },
            "settlement_pending",
            tx.as_str(),
        ),
    ] {
        let link = if hash.is_empty() {
            String::new()
        } else {
            format!("https://sepolia.basescan.org/tx/{hash}")
        };
        let outcome = X402Outcome::Paid {
            notice: "partial response".into(),
            http_status,
            evidence,
            amount: "0.01".into(),
            pay_to: "0xabc".into(),
            resource: "https://example.com".into(),
            settlement: String::new(),
            settlement_tx: hash.into(),
            settlement_explorer: link.clone(),
            body: FetchedBody {
                text: "preview".into(),
                content_type: "image/png".into(),
                saved_file: "preview.png".into(),
                saving_file: "image.png".into(),
                image: Some(InlineImage {
                    mime: "image/png".into(),
                    data: vec![1, 2, 3],
                }),
                ..Default::default()
            },
        };
        let result = super::x402_result(X402Result {
            outcome,
            agent: Some(AgentTrust {
                agent_id: 42,
                chain_id: 84532,
                registered: true,
                wallet: "0xabc".into(),
                wallet_check: "match".into(),
                uri_domain: "example.com".into(),
                resource_domain: "example.com".into(),
                domain_check: "match".into(),
                feedback_clients: None,
            }),
            agent_note: "lookup note".into(),
        })
        .unwrap();
        let content = json!(result.content);
        let body: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["payment"], "unknown");
        assert_eq!(body["status"], status);
        assert_eq!(body["http_status"], http_status);
        assert_eq!(body["settlement_tx"], hash);
        assert_eq!(body["settlement_explorer"], link);
        assert_eq!(body["paid"], true);
        assert_eq!(body["body"], "preview");
        assert_eq!(body["content_type"], "image/png");
        assert_eq!(body["saved_file"], "preview.png");
        assert_eq!(body["saving_file"], "image.png");
        assert_eq!(body["agent"]["agent_id"], 42);
        assert_eq!(body["agent_caution"], super::CAUTION);
        assert_eq!(body["agent_lookup_note"], "lookup note");
        assert!(body["notice"]
            .as_str()
            .unwrap()
            .starts_with("partial response\n"));
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["mimeType"], "image/png");
        assert_eq!(content[1]["data"], "AQID");
    }
}

/// 프로젝트 인자는 앞뒤 공백을 덜어 공용 규칙으로 검사하고, 캐시 우회는 기본 꺼짐이다.
#[test]
fn project_and_fresh_args_are_parsed_and_checked() {
    use super::args::project_arg;
    assert_eq!(project_arg(None).unwrap(), "");
    assert_eq!(
        project_arg(Some("  Weekly report ".into())).unwrap(),
        "Weekly report"
    );
    assert!(project_arg(Some("a\u{202e}b".into())).is_err());
    assert!(project_arg(Some("x".repeat(65))).is_err());
    let x: X402Args =
        serde_json::from_str(r#"{"url":"https://e.com","project":"p","fresh":true}"#).unwrap();
    assert_eq!((x.project.as_deref(), x.fresh), (Some("p"), Some(true)));
    let bare: X402Args = serde_json::from_str(r#"{"url":"https://e.com"}"#).unwrap();
    assert!(bare.project.is_none() && bare.fresh.is_none());
    let pay: PayArgs =
        serde_json::from_str(r#"{"to":"0xabc","amount":"1","project":"p"}"#).unwrap();
    assert_eq!(pay.project.as_deref(), Some("p"));
}

/// `list_services`가 활성 네트워크 필터·`all_networks`·카테고리 정규화·JSON 객체 `sample_body`·오류를 올바르게 처리한다.
#[tokio::test]
async fn list_services_filters_formats_and_rejects_unknown_category() {
    use kura_mcp::catalog::list_services_response_in;
    use kura_mcp::chain::{BASE_MAINNET, BASE_SEPOLIA};
    use kura_mcp::policy::{
        append_custom_service, custom_services_path, CustomServiceInput, BASE_MAINNET_ID,
    };
    use rmcp::handler::server::wrapper::Parameters;
    use rmcp::model::ErrorCode;

    let mainnet = list_services_response_in(None, None, false, BASE_MAINNET).unwrap();
    let mainnet_json = serde_json::to_value(&mainnet).unwrap();
    assert_eq!(mainnet_json["chain_id"], 8453);
    assert_eq!(mainnet_json["network"], "base");
    assert_eq!(mainnet_json["all_networks"], false);
    assert_eq!(mainnet_json["verified_at"], "2026-12-23");
    assert_eq!(mainnet_json["services"].as_array().unwrap().len(), 6);
    let notice = mainnet_json["notice"].as_str().unwrap();
    assert!(notice.contains("auto-trusted") && notice.contains("auto-approved") && notice.contains("402"));

    let search = list_services_response_in(None, Some("  SEARCH "), false, BASE_MAINNET).unwrap();
    let search_json = serde_json::to_value(&search).unwrap();
    let items = search_json["services"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "exa-search");
    assert!(items[0]["sample_body"].is_object());

    let data = list_services_response_in(None, Some("data"), false, BASE_MAINNET).unwrap();
    let data_json = serde_json::to_value(&data).unwrap();
    let data_items = data_json["services"].as_array().unwrap();
    assert_eq!(data_items.len(), 1);
    assert_eq!(data_items[0]["id"], "weatherxm-current");
    assert!(data_items[0].get("sample_body").is_none());

    let sepolia = list_services_response_in(None, None, false, BASE_SEPOLIA).unwrap();
    assert!(sepolia.services.is_empty());

    let all = list_services_response_in(None, None, true, BASE_SEPOLIA).unwrap();
    assert_eq!(all.services.len(), 6);

    // 사용자 추가 서비스(직접 입력 분류 포함) 파일이 있으면 MCP 응답에도 custom: true 로 포함된다.
    let tmp = std::env::temp_dir().join(format!("kura-mcp-custom-svc-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let mut records = Vec::new();
    append_custom_service(
        &mut records,
        CustomServiceInput {
            name: "Custom Weather".into(),
            url: "https://weather.example.org/v1/now".into(),
            category: "금융".into(),
            chain_id: BASE_MAINNET_ID,
            approx_usdc: "0.003".into(),
            summary: "Custom local weather".into(),
            docs_url: "https://weather.example.org/docs".into(),
        },
    )
    .unwrap();
    std::fs::write(
        custom_services_path(&tmp),
        serde_json::to_vec_pretty(&records).unwrap(),
    )
    .unwrap();
    let with_custom = list_services_response_in(Some(&tmp), Some("금융"), false, BASE_MAINNET).unwrap();
    let with_custom_json = serde_json::to_value(&with_custom).unwrap();
    let with_custom_items = with_custom_json["services"].as_array().unwrap();
    assert_eq!(with_custom_items.len(), 1);
    assert_eq!(with_custom_items[0]["id"], "custom-custom-weather");
    assert_eq!(with_custom_items[0]["custom"], true);
    assert_eq!(with_custom_items[0]["category"], "금융");
    assert!(with_custom.categories.iter().any(|c| c == "금융"));
    // 다른 분류로 필터링해도 전체 커스텀 분류가 categories와 오류 안내에 유지된다.
    let search_with_custom =
        list_services_response_in(Some(&tmp), Some("search"), false, BASE_MAINNET).unwrap();
    assert!(search_with_custom.categories.iter().any(|c| c == "금융"));
    let bad_err =
        list_services_response_in(Some(&tmp), Some("unknown-cat"), false, BASE_MAINNET).err().unwrap();
    assert!(bad_err.contains("금융"));
    let _ = std::fs::remove_dir_all(&tmp);

    let server = WalletServer::new();
    let ok = server
        .list_services(Parameters(ListServicesArgs {
            category: None,
            all_networks: Some(true),
        }))
        .await
        .unwrap();
    let ok_json = serde_json::json!(ok.content);
    let parsed: serde_json::Value =
        serde_json::from_str(ok_json[0]["text"].as_str().unwrap()).unwrap();
    assert!(parsed["services"].as_array().unwrap().len() >= 6);

    let err = server
        .list_services(Parameters(ListServicesArgs {
            category: Some("bogus".into()),
            all_networks: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::INVALID_PARAMS);

    let tools = server.tool_router.list_all();
    let ls_tool = tools
        .iter()
        .find(|t| t.name == "list_services")
        .expect("list_services 도구가 tools/list에 있어야 한다");
    let ann = ls_tool.annotations.as_ref().expect("annotations 필수");
    assert_eq!(ann.read_only_hint, Some(true));
    assert_eq!(ann.open_world_hint, Some(false));
    assert!(server
        .get_info()
        .instructions
        .unwrap()
        .contains("list_services"));
}

/// MCP 서버 등록 도구 목록과 `mcpb/manifest.json`의 `tools` 목록이 정확히 일치해야 한다.
#[test]
fn tool_router_names_match_mcpb_manifest_tools() {
    use std::collections::BTreeSet;
    use std::path::Path;

    let server_names: BTreeSet<String> = WalletServer::new()
        .tool_router
        .list_all()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();

    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mcpb/manifest.json");
    let raw = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("manifest.json 읽기 실패 ({}): {e}", manifest_path.display()));
    let json: serde_json::Value = serde_json::from_str(&raw).expect("manifest.json 파싱 실패");
    let manifest_vec: Vec<String> = json["tools"]
        .as_array()
        .expect("manifest.json tools 배열 필요")
        .iter()
        .map(|t| t["name"].as_str().expect("tool.name 문자열 필요").to_string())
        .collect();
    let manifest_names: BTreeSet<String> = manifest_vec.iter().cloned().collect();
    assert_eq!(
        manifest_vec.len(),
        manifest_names.len(),
        "mcpb/manifest.json tools 에 중복 이름이 있습니다"
    );
    assert_eq!(
        server_names, manifest_names,
        "WalletServer 도구 목록과 mcpb/manifest.json tools 목록이 어긋났습니다"
    );
}
