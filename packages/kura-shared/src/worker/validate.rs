// 워커 규칙 입력 검증. 저장 직전과 읽은 직후 모두 같은 규칙을 거친다.

use std::collections::HashSet;

use super::{
    WorkerHttpMethod, WorkerRule, WorkerRulesFile, WorkerTarget, WorkerTrigger,
    LEGACY_MIN_INTERVAL_SECS, MAX_INTERVAL_SECS, MAX_RULE_MEMO_CHARS, MAX_RULE_NAME_CHARS,
    MAX_STATIC_BODY_BYTES, MAX_WORKER_RULES, MIN_INTERVAL_SECS, WORKER_RULES_VERSION,
};
use crate::guard::has_unsafe_control_chars;
use crate::settings::SUPPORTED_CHAIN_IDS;
use crate::validate_public_https_url;

fn slug_ok(id: &str, max: usize) -> bool {
    let bytes = id.as_bytes();
    (1..=max).contains(&bytes.len())
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
        && !id.contains("--")
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// 규칙 ID: 1~48자 ASCII 소문자·숫자와 내부 단일 `-`.
pub fn rule_id_ok(id: &str) -> bool {
    slug_ok(id, 48)
}

/// 서비스 ID: 1~64자 ASCII 소문자·숫자와 내부 단일 `-`(내장·`custom-` 공통).
pub fn service_id_ok(id: &str) -> bool {
    slug_ok(id, 64)
}

/// USDC 십진 문자열을 최소 단위(6자리)와 정규 표기로 바꾼다.
/// 부호·지수·공백·선행 0·7자리 이상 소수·0 이하는 거부한다.
pub fn parse_usdc_micro_units(raw: &str) -> Result<(u64, String), String> {
    let bad = || format!("Invalid USDC amount: {raw:?}");
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(int_part) || int_part.len() > 6 || (int_part.len() > 1 && int_part.starts_with('0'))
    {
        return Err(bad());
    }
    let frac = match frac_part {
        Some(f) if digits(f) && f.len() <= 6 => f,
        Some(_) => return Err(bad()),
        None => "",
    };
    let int_units: u64 = int_part.parse().map_err(|_| bad())?;
    let frac_units: u64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<6}").parse().map_err(|_| bad())?
    };
    let micro = int_units * 1_000_000 + frac_units;
    if micro == 0 {
        return Err("USDC amount must be greater than zero".into());
    }
    let frac_clean = frac.trim_end_matches('0');
    let canonical = if frac_clean.is_empty() {
        int_part.to_string()
    } else {
        format!("{int_part}.{frac_clean}")
    };
    Ok((micro, canonical))
}

// 제어 문자 전체와 BiDi 방향 문자를 함께 막는다.
fn text_ok(s: &str) -> bool {
    !has_unsafe_control_chars(s)
}

fn check_body(body: &Option<serde_json::Value>) -> Result<(), String> {
    let Some(body) = body else {
        return Ok(());
    };
    if !body.is_object() {
        return Err("Static body must be a JSON object".into());
    }
    let len = serde_json::to_vec(body).map_err(|e| e.to_string())?.len();
    if len > MAX_STATIC_BODY_BYTES {
        return Err(format!("Static body exceeds {MAX_STATIC_BODY_BYTES} bytes"));
    }
    Ok(())
}

fn validate_target(target: &WorkerTarget) -> Result<WorkerTarget, String> {
    match target {
        WorkerTarget::Url { url, method, body } => {
            let (_, url) = validate_public_https_url(url)?;
            if *method == WorkerHttpMethod::Get && body.is_some() {
                return Err("GET requests cannot carry a body".into());
            }
            check_body(body)?;
            Ok(WorkerTarget::Url {
                url,
                method: *method,
                body: body.clone(),
            })
        }
        WorkerTarget::Service {
            service_id,
            method,
            body,
        } => {
            if !service_id_ok(service_id) {
                return Err(format!("Invalid service id: {service_id:?}"));
            }
            if body.is_some() && *method != Some(WorkerHttpMethod::Post) {
                return Err("A body requires method POST".into());
            }
            check_body(body)?;
            Ok(target.clone())
        }
    }
}

/// 규칙 한 건을 검증하고 정규화(이름·메모 trim, 금액·URL 정규 표기)한 사본을 돌려준다.
pub fn validate_worker_rule(rule: &WorkerRule) -> Result<WorkerRule, String> {
    if !rule_id_ok(&rule.id) {
        return Err(format!("Invalid rule id: {:?}", rule.id));
    }
    let name = rule.name.trim();
    let name_len = name.chars().count();
    if !(1..=MAX_RULE_NAME_CHARS).contains(&name_len) || !text_ok(name) {
        return Err(format!(
            "Rule name must be 1..={MAX_RULE_NAME_CHARS} characters"
        ));
    }
    let memo = rule.memo.trim();
    if memo.chars().count() > MAX_RULE_MEMO_CHARS || !text_ok(memo) {
        return Err(format!(
            "Rule memo must be at most {MAX_RULE_MEMO_CHARS} characters"
        ));
    }
    if !SUPPORTED_CHAIN_IDS.contains(&rule.chain_id) {
        return Err(format!("Unsupported chain_id: {}", rule.chain_id));
    }
    let trigger = match rule.trigger {
        WorkerTrigger::Interval { every_secs } => {
            if !(LEGACY_MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&every_secs) {
                return Err(format!(
                    "Interval must be {MIN_INTERVAL_SECS}..={MAX_INTERVAL_SECS} seconds"
                ));
            }
            WorkerTrigger::Interval {
                every_secs: every_secs.max(MIN_INTERVAL_SECS),
            }
        }
        WorkerTrigger::Manual => WorkerTrigger::Manual,
    };
    let target = validate_target(&rule.target)?;
    let (_, max_price_usdc) = parse_usdc_micro_units(&rule.max_price_usdc)?;
    Ok(WorkerRule {
        id: rule.id.clone(),
        name: name.to_string(),
        enabled: rule.enabled,
        chain_id: rule.chain_id,
        trigger,
        target,
        max_price_usdc,
        notify: rule.notify,
        memo: memo.to_string(),
        created_at: rule.created_at,
        updated_at: rule.updated_at,
    })
}

/// 규칙 파일 전체를 검증한다(버전·개수 상한·중복 ID).
pub fn validate_worker_rules_file(file: WorkerRulesFile) -> Result<WorkerRulesFile, String> {
    if file.v != WORKER_RULES_VERSION {
        return Err(format!("Unsupported worker rules version: {}", file.v));
    }
    if file.rules.len() > MAX_WORKER_RULES {
        return Err(format!("Worker rules exceed limit ({MAX_WORKER_RULES})"));
    }
    let mut ids = HashSet::new();
    let mut rules = Vec::with_capacity(file.rules.len());
    for rule in &file.rules {
        let clean = validate_worker_rule(rule)?;
        if !ids.insert(clean.id.clone()) {
            return Err(format!("Duplicate rule id: {}", clean.id));
        }
        rules.push(clean);
    }
    Ok(WorkerRulesFile {
        v: file.v,
        paused: file.paused,
        rules,
    })
}

/// 실행 기록 문자열에서 제어·방향 문자를 지우고 글자 수 상한으로 자른다.
pub fn sanitize_run_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !has_unsafe_control_chars(c.encode_utf8(&mut [0; 4])))
        .take(max_chars)
        .collect()
}
