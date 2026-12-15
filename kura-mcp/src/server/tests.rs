// MCP 도구 입력 인자 스키마·역직렬화 단위 테스트.

use super::args::{AgentArgs, HistoryArgs, PayArgs, X402Args};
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
