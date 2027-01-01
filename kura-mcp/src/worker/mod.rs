// 격리 자동화 워커 실행 코어. CLI(`kura worker`)와 통합 테스트가 공유한다.
// 규칙 대상은 매 실행 직전에 다시 검증하고, 결제는 `kura-worker` 키로 서명한 무인 요청만 보낸다.

use std::path::Path;

use crate::fetch::FetchRequest;
use crate::flow::X402Options;
use crate::policy::worker::{
    parse_usdc_micro_units, WorkerHttpMethod, WorkerRule, WorkerRunRecord, WorkerRunTrigger,
    WorkerTarget,
};
use crate::policy::{all_services_in, validate_public_https_url, CUSTOM_SERVICE_PREFIX};
use crate::{tf, ts};

mod exec;

pub use exec::execute_target_in;

/// 실행 직전에 확정한 요청 대상.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTarget {
    pub url: String,
    pub request: FetchRequest,
}

fn method_of(raw: &str) -> Result<WorkerHttpMethod, String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "GET" => Ok(WorkerHttpMethod::Get),
        "POST" => Ok(WorkerHttpMethod::Post),
        other => Err(tf!(
            "워커는 GET·POST 서비스만 실행합니다: {other}",
            "The worker only runs GET or POST services: {other}"
        )),
    }
}

fn build(
    url: &str,
    method: WorkerHttpMethod,
    body: Option<&serde_json::Value>,
) -> Result<ResolvedTarget, String> {
    let (_, url) = validate_public_https_url(url)?;
    if method == WorkerHttpMethod::Get && body.is_some() {
        return Err(ts!("GET 요청에는 본문을 실을 수 없습니다.", "GET requests cannot carry a body.").into());
    }
    let request = FetchRequest::build(Some(method.as_str()), &[], body)?;
    Ok(ResolvedTarget { url, request })
}

/// 규칙 대상을 공개 HTTPS 요청으로 확정한다. 서비스 목록 손상·체인 불일치·미등록은 모두 실패다.
pub fn resolve_rule_target(dir: &Path, rule: &WorkerRule) -> Result<ResolvedTarget, String> {
    match &rule.target {
        WorkerTarget::Url { url, method, body } => build(url, *method, body.as_ref()),
        WorkerTarget::Service {
            service_id,
            method,
            body,
        } => {
            let (services, broken) = all_services_in(dir);
            if broken.is_some() && service_id.starts_with(CUSTOM_SERVICE_PREFIX) {
                return Err(ts!(
                    "사용자 추가 서비스 목록을 읽지 못해 실행하지 않았습니다.",
                    "Couldn't read the custom services list, so nothing ran."
                )
                .into());
            }
            let service = services
                .iter()
                .find(|s| s.id == service_id.as_str())
                .ok_or_else(|| {
                    tf!(
                        "서비스를 찾지 못했습니다: {service_id}",
                        "Service not found: {service_id}"
                    )
                })?;
            if service.chain_id != rule.chain_id {
                return Err(ts!(
                    "서비스 네트워크가 규칙과 다릅니다.",
                    "The service is on a different network than this rule."
                )
                .into());
            }
            let method = match method {
                Some(m) => *m,
                None => method_of(&service.method)?,
            };
            build(&service.url, method, body.as_ref())
        }
    }
}

/// 운영 경로의 요청 선택지. 공개 HTTPS 강제와 워커 키 지정은 여기서만 정한다.
fn worker_options(rule: &WorkerRule, headless: bool, fresh: bool) -> Result<X402Options, String> {
    let (max_micro, _) = parse_usdc_micro_units(&rule.max_price_usdc)?;
    Ok(X402Options {
        project: String::new(),
        fresh,
        max_price_micro_usdc: Some(max_micro),
        headless_auto_only: headless,
        agent_id_override: Some(crate::policy::WORKER_AGENT_ID.into()),
        require_public_https: true,
        submit_mark: None,
    })
}

/// 규칙 1건을 실행하고 기록을 남긴다. 체인이 다르거나 대상이 확정되지 않으면 외부 요청 없이 끝난다.
pub async fn execute_rule_in(
    dir: &Path,
    rule: &WorkerRule,
    trigger: WorkerRunTrigger,
    headless: bool,
    fresh: bool,
    active_chain_id: u64,
) -> WorkerRunRecord {
    let prepared = worker_options(rule, headless, fresh)
        .and_then(|opts| Ok((resolve_rule_target(dir, rule)?, opts)));
    exec::run_prepared(dir, rule, trigger, active_chain_id, prepared).await
}

#[cfg(test)]
mod tests;
