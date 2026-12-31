// 웹뷰 CSP 설정(tauri.conf.json) 회귀 검사.

use std::collections::HashMap;

fn parse_csp(raw: &str) -> HashMap<String, Vec<String>> {
    raw.split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut tokens = part.split_whitespace();
            let name = tokens.next().expect("CSP 디렉티브 이름").to_lowercase();
            let values = tokens.map(str::to_owned).collect();
            (name, values)
        })
        .collect()
}

#[test]
fn tauri_conf_enforces_strict_webview_csp() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json 파싱");
    let security = &conf["app"]["security"];

    let csp = security["csp"]
        .as_str()
        .expect("app.security.csp는 문자열이어야 한다");
    assert!(!csp.trim().is_empty(), "app.security.csp가 비어 있다");
    assert!(
        !csp.contains("'unsafe-eval'"),
        "app.security.csp에 unsafe-eval을 허용할 수 없다"
    );

    let directives = parse_csp(csp);
    assert_eq!(
        directives.get("default-src").map(Vec::as_slice),
        Some(&["'self'".to_owned()][..])
    );
    assert_eq!(
        directives.get("script-src").map(Vec::as_slice),
        Some(&["'self'".to_owned()][..])
    );
    assert_eq!(
        directives.get("object-src").map(Vec::as_slice),
        Some(&["'none'".to_owned()][..])
    );
    assert_eq!(
        directives.get("base-uri").map(Vec::as_slice),
        Some(&["'none'".to_owned()][..])
    );
    assert_eq!(
        directives.get("form-action").map(Vec::as_slice),
        Some(&["'none'".to_owned()][..])
    );
    assert_eq!(
        directives.get("frame-ancestors").map(Vec::as_slice),
        Some(&["'none'".to_owned()][..])
    );
    let connect_src = directives
        .get("connect-src")
        .expect("connect-src 디렉티브 누락");
    assert!(connect_src.iter().any(|v| v == "'self'"));
    assert!(connect_src.iter().any(|v| v == "ipc:"));
    assert!(connect_src.iter().any(|v| v == "http://ipc.localhost"));
    assert!(
        directives
            .values()
            .flatten()
            .all(|v| v != "*" && v != "'unsafe-eval'"),
        "프로덕션 CSP에 와일드카드나 unsafe-eval이 포함되면 안 된다"
    );

    let dev_csp = security["devCsp"]
        .as_str()
        .expect("app.security.devCsp는 개발 서버용 문자열이어야 한다");
    assert!(!dev_csp.contains("'unsafe-eval'"));
    let dev_directives = parse_csp(dev_csp);
    let dev_connect = dev_directives
        .get("connect-src")
        .expect("devCsp connect-src 누락");
    assert!(dev_connect.iter().any(|v| v == "http://localhost:1420"));
    assert!(dev_connect.iter().any(|v| v == "ws://localhost:1420"));
}
