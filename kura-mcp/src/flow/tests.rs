// x402 실행 흐름·리다이렉트 차단·정산 링크·결과 상태 단위 테스트.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use crate::fetch::{FetchRequest, FetchedBody};
use crate::x402::{self, SettlementEvidence};

use super::deliver::{deliver, payment_url_ok, seller_settlement_link, Delivery};
use super::*;

mod cache;
mod contract;
#[cfg(unix)]
mod resilience;
mod settlement;

/// 결제는 HTTPS 또는 로컬 루프백 HTTP만 허용한다.
#[test]
fn payment_only_over_https_or_loopback() {
    let ok = |u: &str| payment_url_ok(&reqwest::Url::parse(u).unwrap());
    assert!(ok("https://api.exa.ai/search"));
    assert!(ok("http://localhost:4021/paid"));
    assert!(ok("http://127.0.0.1:8080/x"));
    assert!(ok("http://[::1]:8080/x"));
    assert!(ok("http://kadi.localhost/x"));
    assert!(!ok("http://api.example.com/paid"));
    assert!(!ok("http://10.0.0.5/paid"));
    assert!(!ok("http://localhost.evil.com/paid"));
    assert!(!ok("ftp://localhost/x"));
}

#[test]
fn to_json_with_receipt_includes_and_consumes_receipt_sha256() {
    let tx = format!("0x{}", "ab".repeat(32));
    crate::payment::note_receipt(&tx, "deadbeef");
    let out = X402Outcome::Paid {
        notice: String::new(),
        http_status: 200,
        evidence: SettlementEvidence::Verified { tx: tx.clone() },
        amount: "0.01".into(),
        pay_to: "0x1111111111111111111111111111111111111111".into(),
        resource: "https://api.example/data".into(),
        settlement: String::new(),
        settlement_tx: tx,
        settlement_explorer: String::new(),
        body: FetchedBody::text("ok"),
    };
    let first = out.to_json_with_receipt();
    assert_eq!(first["receipt_sha256"], "deadbeef");
    let second = out.to_json_with_receipt();
    assert!(second.get("receipt_sha256").is_none());
}

/// 목 서버가 수신한 HTTP 요청.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(s: &mut TcpStream, body_limit: usize) -> Seen {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break buf.len();
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("").to_string();
    let path = first.next().unwrap_or("").to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < len.min(body_limit) {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Seen {
        method,
        path,
        headers,
        body,
    }
}

/// 미리 정한 HTTP 응답 목록을 순서대로 반환하고 수신 요청을 채널로 전달하는 목 서버.
fn spawn_mock(answers: Vec<String>) -> (String, std::sync::mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    (base, serve_mock(listener, answers))
}

fn serve_mock(listener: TcpListener, answers: Vec<String>) -> std::sync::mpsc::Receiver<Seen> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for answer in answers {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            let seen = read_request(&mut s, usize::MAX);
            let _ = s.write_all(answer.as_bytes());
            let _ = s.flush();
            let _ = tx.send(seen);
        }
    });
    rx
}

fn assert_no_retry(listener: &TcpListener) {
    // 응답 횟수만 제한하면 재시도한 연결을 놓칠 수 있다.
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn http(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )
}

fn sample_request() -> FetchRequest {
    FetchRequest::build(
        Some("POST"),
        &[("X-Client".into(), "kura-test".into())],
        Some(&serde_json::json!({"query": "결제한 바로 그 질문", "numResults": 3})),
    )
    .unwrap()
}

fn submission() -> x402::Submission {
    x402::Submission {
        header_name: "PAYMENT-SIGNATURE",
        value: "c2lnbmVk".into(),
        response_header: "PAYMENT-RESPONSE",
    }
}

fn expected_payment(amount: &'static str) -> x402::SettlementExpect<'static> {
    x402::SettlementExpect {
        protocol_version: 2,
        chain_id: 84532,
        payer: "0x1111111111111111111111111111111111111111",
        amount,
    }
}

#[test]
fn seller_settlement_link_tracks_verified_and_pending_only() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "ab".repeat(32));
    let prefix = "https://basescan.org/tx/";
    for evidence in [Verified { tx: tx.clone() }, Pending { tx: tx.clone() }] {
        assert_eq!(
            seller_settlement_link(&evidence, prefix),
            (tx.clone(), format!("{prefix}{tx}"))
        );
    }
    for evidence in [
        Unverified,
        HttpRejected,
        Failed { tx },
        Pending { tx: String::new() },
    ] {
        assert_eq!(
            seller_settlement_link(&evidence, prefix),
            (String::new(), String::new())
        );
    }
}

/// 결제 재요청이 첫 요청과 동일한 method·headers·body를 전송하는지 검증한다.
#[tokio::test]
async fn paid_retry_repeats_method_headers_and_body() {
    #[cfg(unix)]
    if resilience::isolated_home(&[crate::chain::BASE_SEPOLIA]).is_none() {
        return;
    }
    let (base, rx) = spawn_mock(vec![
        // 첫 요청은 200으로 받아 GUI 승인 단계 없이 송신 바이트만 검증한다.
        http("200 OK", "", r#"{"free":true}"#),
        http("200 OK", "", r#"{"results":[]}"#),
    ]);
    let url = format!("{base}/search");
    let request = sample_request();

    let first = run_x402(&url, &request, None, None).await.unwrap();
    assert!(matches!(
        first.outcome,
        X402Outcome::NotPaid {
            http_status: 200,
            ..
        }
    ));
    let probe = rx.recv().unwrap();

    let paid = deliver(Delivery {
        dir: None,
        sub: submission(),
        url: &url,
        request: &request,
        payment_nonce: None,
        expect: expected_payment("7000"),
        root_owner: None,
        explorer_prefix: "https://x/tx/",
        amount: "0.007".into(),
        pay_to: "0xabc".into(),
        resource: url.clone(),
        opts: &crate::flow::X402Options::default(),
    })
    .await
    .unwrap();
    assert!(matches!(
        paid,
        X402Outcome::Paid {
            evidence: SettlementEvidence::Unverified,
            ..
        }
    ));
    let retry = rx.recv().unwrap();

    assert_eq!(probe.method, "POST");
    assert_eq!(retry.method, probe.method);
    assert_eq!(retry.path, probe.path);
    assert_eq!(retry.body, probe.body);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&retry.body).unwrap(),
        serde_json::json!({"query": "결제한 바로 그 질문", "numResults": 3})
    );
    for h in ["x-client", "content-type"] {
        assert!(probe.header(h).is_some(), "첫 요청에 {h} 가 없다");
        assert_eq!(retry.header(h), probe.header(h), "{h} 가 갈렸다");
    }
    // 결제 헤더만 추가된다.
    assert_eq!(probe.header("payment-signature"), None);
    assert_eq!(retry.header("payment-signature"), Some("c2lnbmVk"));
}

/// 결제 재요청은 리다이렉트를 따라가지 않아 결제 헤더가 타 호스트로 유출되지 않는다.
#[tokio::test]
async fn paid_retry_does_not_follow_redirects() {
    #[cfg(unix)]
    if resilience::isolated_home(&[crate::chain::BASE_SEPOLIA]).is_none() {
        return;
    }
    let (elsewhere, other_rx) = spawn_mock(vec![http("200 OK", "", "{}")]);
    let (base, rx) = spawn_mock(vec![http(
        "302 Found",
        &format!("Location: {elsewhere}/steal\r\n"),
        "",
    )]);
    let url = format!("{base}/search");
    let out = deliver(Delivery {
        dir: None,
        sub: submission(),
        url: &url,
        request: &sample_request(),
        payment_nonce: None,
        expect: expected_payment("7000"),
        root_owner: None,
        explorer_prefix: "https://x/tx/",
        amount: "0.007".into(),
        pay_to: "0xabc".into(),
        resource: url.clone(),
        opts: &crate::flow::X402Options::default(),
    })
    .await
    .unwrap();
    assert!(matches!(
        out,
        X402Outcome::Paid {
            http_status: 302,
            evidence: SettlementEvidence::HttpRejected,
            ..
        }
    ));
    assert_eq!(
        rx.recv().unwrap().header("payment-signature"),
        Some("c2lnbmVk")
    );
    assert!(
        other_rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err(),
        "리다이렉트를 따라가 결제 헤더가 다른 곳으로 갔다"
    );
}

/// 결제 후 응답 본문이 중간에 끊기면 부분 본문을 보존하고 재결제 경고 `notice`를 포함한다.
#[tokio::test]
async fn paid_response_cut_short_is_not_plain_success() {
    #[cfg(unix)]
    if resilience::isolated_home(&[crate::chain::BASE_SEPOLIA]).is_none() {
        return;
    }
    for status in ["200 OK", "502 Bad Gateway"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/gen", listener.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{{\"part\":1,"
        );
        let rx = serve_mock(listener.try_clone().unwrap(), vec![answer]);
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            deliver(Delivery {
                dir: None,
                sub: submission(),
                url: &url,
                request: &sample_request(),
                payment_nonce: None,
                expect: expected_payment("30000"),
                root_owner: None,
                explorer_prefix: "https://x/tx/",
                amount: "0.03".into(),
                pay_to: "0xabc".into(),
                resource: url.clone(),
                opts: &crate::flow::X402Options::default(),
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            rx.recv().unwrap().header("payment-signature"),
            Some("c2lnbmVk")
        );
        assert_no_retry(&listener);
        let X402Outcome::Paid { notice, body, .. } = &out else {
            panic!("Paid 가 아니다");
        };
        assert!(body.incomplete);
        assert!(body.text.starts_with("{\"part\":1,"), "{}", body.text);
        assert!(!notice.is_empty());
        let result = out.to_json();
        assert_eq!(out.payment_state(), PAYMENT_UNKNOWN);
        if status.starts_with("200") {
            assert_eq!(result["status"], "settlement_unverified");
            assert!(result["notice"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{notice}\n")));
        } else {
            assert_eq!(result["status"], "settlement_failed");
            assert_eq!(result["notice"], *notice);
        }
    }
}

/// 상대 경로 Location을 절대 URL로 안내하고 304는 리다이렉트로 차단하지 않는다.
#[tokio::test]
async fn probe_redirect_location_is_resolved() {
    #[cfg(unix)]
    if resilience::isolated_home(&[crate::chain::BASE_SEPOLIA]).is_none() {
        return;
    }
    let (base, _rx) = spawn_mock(vec![http(
        "308 Permanent Redirect",
        "Location: /v2/search\r\n",
        "",
    )]);
    let err = match run_x402(&format!("{base}/search"), &sample_request(), None, None).await {
        Err(e) => e,
        Ok(_) => panic!("리다이렉트를 따라갔다"),
    };
    assert!(err.contains(&format!("{base}/v2/search")), "{err}");

    let (base, _rx) = spawn_mock(vec![http("304 Not Modified", "", "")]);
    let out = run_x402(&format!("{base}/x"), &sample_request(), None, None)
        .await
        .unwrap();
    assert!(matches!(
        out.outcome,
        X402Outcome::NotPaid {
            http_status: 304,
            ..
        }
    ));
}

/// method·headers·body가 있는 첫 요청은 리다이렉트에서 중단하고 결제하지 않는다.
#[tokio::test]
async fn probe_with_body_stops_at_redirect() {
    #[cfg(unix)]
    if resilience::isolated_home(&[crate::chain::BASE_SEPOLIA]).is_none() {
        return;
    }
    let (elsewhere, other_rx) = spawn_mock(vec![http("200 OK", "", "{}")]);
    let (base, _rx) = spawn_mock(vec![http(
        "301 Moved Permanently",
        &format!("Location: {elsewhere}/new\r\n"),
        "",
    )]);
    let err = match run_x402(&format!("{base}/old"), &sample_request(), None, None).await {
        Err(e) => e,
        Ok(_) => panic!("리다이렉트를 따라갔다"),
    };
    assert!(err.contains(&format!("{elsewhere}/new")), "{err}");
    assert!(other_rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .is_err());
}

fn no_content(reason: &str) -> X402Outcome {
    X402Outcome::PaidNoContent {
        reason: reason.into(),
        notice: "n".into(),
    }
}

fn paid(evidence: SettlementEvidence) -> X402Outcome {
    X402Outcome::Paid {
        notice: String::new(),
        http_status: if evidence == SettlementEvidence::HttpRejected {
            402
        } else {
            200
        },
        evidence,
        amount: "0.01".into(),
        pay_to: "0xabc".into(),
        resource: "https://ex.com/a".into(),
        settlement: String::new(),
        settlement_tx: String::new(),
        settlement_explorer: String::new(),
        body: FetchedBody::default(),
    }
}

/// 모든 `X402Outcome` 배리언트의 `payment_state`·`paid`·JSON 호환 필드를 검증한다.
#[test]
fn payment_state_table() {
    use SettlementEvidence::*;
    let tx = format!("0x{}", "ab".repeat(32));
    let cases: Vec<(X402Outcome, &str)> = vec![
        (
            X402Outcome::NotPaid {
                http_status: 200,
                body: FetchedBody::default(),
            },
            PAYMENT_NONE,
        ),
        (
            X402Outcome::Declined {
                status: "rejected".into(),
                detail: String::new(),
            },
            PAYMENT_NONE,
        ),
        (no_content("unknown"), PAYMENT_UNKNOWN),
        (no_content("someday-new"), PAYMENT_UNKNOWN), // 미정의 사유는 unknown 유지
        (paid(Pending { tx: tx.clone() }), PAYMENT_UNKNOWN),
        (paid(Verified { tx }), PAYMENT_CONFIRMED),
        (paid(Failed { tx: String::new() }), PAYMENT_UNKNOWN),
        (paid(HttpRejected), PAYMENT_UNKNOWN),
        (paid(Unverified), PAYMENT_UNKNOWN),
    ];
    for (o, want) in &cases {
        assert_eq!(o.payment_state(), *want, "{}", o.to_json());
        // 하위 호환 `paid`는 `payment != "none"`과 같다.
        assert_eq!(o.paid(), *want != PAYMENT_NONE);
        assert_eq!(o.to_json()["payment"], *want);
        assert_eq!(o.to_json()["paid"], *want != PAYMENT_NONE);
    }
    // 기존 JSON 호환 필드(`tx`, `explorer`)는 빈 문자열 유지.
    for (o, _) in cases.into_iter().filter(|(o, _)| o.paid()) {
        let j = o.to_json();
        assert_eq!(j["tx"], "");
        assert_eq!(j["explorer"], "");
    }
}

#[test]
fn unverified_keeps_both_storage_and_truncation_warnings() {
    use crate::i18n::Lang;
    let body = FetchedBody {
        save_failed: true,
        incomplete: true,
        ..Default::default()
    };
    let mut out = paid(SettlementEvidence::Unverified);
    let X402Outcome::Paid { notice, .. } = &mut out else {
        unreachable!()
    };
    *notice = super::deliver::response_notice(&body);
    let combined = out.notice(Lang::En);
    assert_eq!(combined.lines().count(), 3);
    assert!(combined
        .lines()
        .last()
        .unwrap()
        .contains("Do not pay again"));
}

#[test]
fn pending_preserves_response_and_warns_in_both_languages() {
    use crate::i18n::Lang;
    let tx = format!("0x{}", "ab".repeat(32));
    for status in [202, 402] {
        let evidence = SettlementEvidence::Pending { tx: tx.clone() };
        let (settlement_tx, settlement_explorer) =
            seller_settlement_link(&evidence, "https://basescan.org/tx/");
        let out = X402Outcome::Paid {
            notice: "save warning".into(),
            http_status: status,
            evidence,
            amount: "0.01".into(),
            pay_to: "0xabc".into(),
            resource: "https://example.com".into(),
            settlement: "raw".into(),
            settlement_tx,
            settlement_explorer,
            body: FetchedBody::text("content"),
        };
        let result = out.to_json();
        assert_eq!(result["status"], "settlement_pending");
        assert_eq!(result["payment"], "unknown");
        assert_eq!(result["paid"], true);
        assert_eq!(result["http_status"], status);
        assert_eq!(result["settlement_tx"], tx);
        assert_eq!(
            result["settlement_explorer"],
            format!("https://basescan.org/tx/{tx}")
        );
        assert_eq!(result["body"], "content");
        for (lang, report, unconfirmed, warning) in [
            (
                Lang::Ko,
                "판매자가 정산 대기",
                "아직 온체인 정산을 확인하지 못했습니다",
                "자동으로 재시도하지 마십시오",
            ),
            (
                Lang::En,
                "The seller reported",
                "not yet confirmed settlement on-chain",
                "Never retry automatically",
            ),
        ] {
            let notice = out.notice(lang);
            assert!(notice.starts_with("save warning\n"));
            assert!(
                notice.contains(report) && notice.contains(unconfirmed) && notice.contains(warning)
            );
        }
    }
}

#[test]
fn public_redirect_cannot_target_local_or_mapped_addresses() {
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "172.20.0.1",
        "192.168.0.1",
        "169.254.169.254",
        "100.64.1.1",
        "::1",
        "::",
        "::ffff:127.0.0.1",
        "fe80::1",
        "fd00::1",
    ] {
        assert!(super::probe::local(ip.parse().unwrap()), "{ip}");
    }
    assert!(!super::probe::local("8.8.8.8".parse().unwrap()));
}

#[test]
fn manual_redirect_policy_uses_current_url_and_a_single_hop_limit() {
    let a = reqwest::Url::parse("https://a.example/x/step").unwrap();
    let get = FetchRequest::get();
    let follow = |target, count| super::probe::next_hop(&a, Some(target), &get, 302, count, true);
    for code in [301, 302, 303, 307, 308] {
        assert!(crate::fetch::redirect_status(code));
    }
    for code in [200, 300, 304, 305, 402] {
        assert!(!crate::fetch::redirect_status(code));
    }
    assert_eq!(follow("../y", 10).unwrap().as_str(), "https://a.example/y");
    assert!(follow("/y", 11).is_err());
    assert_eq!(
        follow("//b.example/pay", 1).unwrap().as_str(),
        "https://b.example/pay"
    );
    for dest in [
        "http://localhost/",
        "http://10.0.0.2",
        "http://[::ffff:127.0.0.1]/",
        "http://2130706433",
        "file:///private",
        "https://user@do.not.use/",
    ] {
        assert!(follow(dest, 1).is_err(), "{dest}");
    }
    assert!(super::probe::next_hop(&a, Some("/x"), &sample_request(), 307, 1, true).is_err());
}
