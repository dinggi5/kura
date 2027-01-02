// 규칙 입력 병합·검증 — 화면 입력을 저장할 규칙으로 바꾸고, 서비스 대상이 실제로 실행 가능한지 확인한다.
// 디스크는 읽기만 하며(서비스 목록), 저장은 `storage`가 무결성 기준점과 함께 맡는다.

use super::WorkerRuleInput;
use crate::i18n::{tf, ts};
use crate::policy::worker::{
    rule_id_ok, validate_worker_rules_file, WorkerRule, WorkerRulesFile, WorkerTarget,
    MAX_WORKER_RULES,
};
use crate::policy::{all_services_in, CUSTOM_SERVICE_PREFIX};
use crate::store::{data_dir, now_secs};
use std::path::Path;

const SLUG_MAX: usize = 40;

/// 서비스 대상 규칙은 서비스가 있고 같은 네트워크이며 본문·메서드가 맞을 때만 저장한다.
pub(super) fn check_service(dir: &Path, rule: &WorkerRule) -> Result<(), String> {
    let WorkerTarget::Service {
        service_id, method, ..
    } = &rule.target
    else {
        return Ok(());
    };
    let (services, broken) = all_services_in(dir);
    if broken.is_some() && service_id.starts_with(CUSTOM_SERVICE_PREFIX) {
        return Err(ts!(
            "사용자 추가 서비스 목록을 읽지 못해 저장하지 않았습니다.",
            "Couldn't read the custom services list, so nothing was saved."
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
    if method.is_none() {
        let m = service.method.trim();
        if !m.is_empty() && !m.eq_ignore_ascii_case("GET") && !m.eq_ignore_ascii_case("POST") {
            return Err(tf!(
                "워커는 GET·POST 서비스만 실행합니다: {m}",
                "The worker only runs GET or POST services: {m}"
            ));
        }
    }
    Ok(())
}

/// 이름에서 ASCII 슬러그를 만들고 기존 ID와 겹치지 않게 번호를 붙인다.
pub(super) fn unique_id(name: &str, taken: &[&str]) -> String {
    let mut base = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
        if base.len() >= SLUG_MAX {
            break;
        }
    }
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "rule" } else { base };
    let mut id = base.to_string();
    let mut n = 2u32;
    while taken.contains(&id.as_str()) || !rule_id_ok(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// 입력을 기존 파일에 합친다(디스크는 건드리지 않음). 돌려주는 규칙은 정규화 전 사본이다.
pub(super) fn merge(
    mut file: WorkerRulesFile,
    input: &WorkerRuleInput,
    chain_id: u64,
    now: u64,
) -> Result<(WorkerRulesFile, WorkerRule), String> {
    let wanted = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(id) = wanted {
        if !rule_id_ok(id) {
            return Err(tf!(
                "규칙 ID가 올바르지 않습니다: {id}",
                "Invalid rule ID: {id}"
            ));
        }
    }
    let pos = wanted.and_then(|id| file.rules.iter().position(|r| r.id == id));
    if pos.is_none() && file.rules.len() >= MAX_WORKER_RULES {
        return Err(tf!(
            "자동화 규칙은 최대 {}개까지 만들 수 있습니다.",
            "You can create up to {} automation rules.",
            MAX_WORKER_RULES
        ));
    }
    let id = match wanted {
        Some(id) => id.to_string(),
        None => {
            let taken: Vec<&str> = file.rules.iter().map(|r| r.id.as_str()).collect();
            unique_id(&input.name, &taken)
        }
    };
    let rule = WorkerRule {
        id,
        name: input.name.clone(),
        enabled: input.enabled,
        chain_id: input.chain_id.unwrap_or(chain_id),
        trigger: input.trigger,
        target: input.target.clone(),
        max_price_usdc: input.max_price_usdc.trim().to_string(),
        notify: input.notify,
        memo: input.memo.clone().unwrap_or_default(),
        created_at: pos.map_or(now, |i| file.rules[i].created_at),
        updated_at: pos.map_or(now, |i| now.max(file.rules[i].updated_at.saturating_add(1))),
    };
    match pos {
        Some(i) => file.rules[i] = rule.clone(),
        None => file.rules.push(rule.clone()),
    }
    Ok((file, rule))
}

/// 저장 전 미리 검증한다(키 발급 같은 부수 효과 전에 잘못된 입력을 거른다).
pub(super) fn precheck(
    file: &WorkerRulesFile,
    input: &WorkerRuleInput,
    chain_id: u64,
) -> Result<(), String> {
    let (merged, rule) = merge(file.clone(), input, chain_id, now_secs())?;
    validate_worker_rules_file(merged)?;
    check_service(&data_dir()?, &rule)
}
