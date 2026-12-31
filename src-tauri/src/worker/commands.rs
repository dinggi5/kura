// 워커 Tauri 커맨드 — 검증·저장·프로세스는 하위 모듈이 맡고, 여기서는 순서(키 → 저장 → 감독 갱신)와 이벤트만 잇는다.

use super::process::CliSpawner;
use super::storage::{self, RulesIntegrity};
use super::supervisor::{HOLD_KEY, HOLD_RESET};
use super::{bridge, status, WorkerRuleInput, WorkerRulesView, WorkerRunsView, WorkerStatusView};
use crate::agents::{self, keys, view::MandateView};
use crate::chain::active_chain;
use crate::finance::{GateError, GatePhase, FINANCE_GATE};
use crate::policy::worker::{WorkerRule, WorkerRulesFile, WorkerRunRecord};
use crate::policy::WORKER_AGENT_ID;
use tauri::{AppHandle, Emitter};

fn changed(app: &AppHandle) {
    let _ = app.emit("worker://changed", ());
}

/// 데몬·1회 실행을 멈춘 채 키를 회수하고, 끝나면 다시 판정한다.
pub(super) fn revoke_worker_key_inner(password: Option<String>) -> Result<(), String> {
    let _hold = super::Hold::new(HOLD_KEY);
    keys::revoke(WORKER_AGENT_ID, password)
}

fn has_worker_key_artifact() -> bool {
    agents::registered_address(WORKER_AGENT_ID).is_some()
        || keys::read_key(WORKER_AGENT_ID).is_ok_and(|k| k.is_some())
}

/// 위임장이 하나라도 걸려 있는지. 확인하지 못하면 걸려 있다고 본다(자동 회수 안 함).
fn has_mandate_heads() -> bool {
    crate::seal::gate::sealed_agents().map_or(true, |s| {
        s.agents
            .get(WORKER_AGENT_ID)
            .is_some_and(|a| !a.mandate_heads.is_empty())
    })
}

fn writable_or_fresh() -> Result<WorkerRulesFile, String> {
    match storage::load_verified_rules() {
        RulesIntegrity::Fresh => Ok(WorkerRulesFile::default()),
        RulesIntegrity::Verified(f) => Ok(f),
        RulesIntegrity::Tampered => Err(storage::tampered()),
        RulesIntegrity::StoreUnavailable(e) => Err(e),
    }
}

/// 키 발급은 규칙 잠금 밖에서 먼저 끝낸다. 잠긴 세션이면 디스크를 바꾸기 전에 `SEAL_NEEDS_UNLOCK`.
pub(super) fn save_rule(
    input: WorkerRuleInput,
    password: Option<String>,
) -> Result<WorkerRule, String> {
    let chain_id = active_chain().chain_id;
    let current = writable_or_fresh()?;
    super::rules::precheck(&current, &input, chain_id)?;
    let wanted = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let exists = wanted.is_some_and(|id| current.rules.iter().any(|r| r.id == id));
    if !exists || input.enabled {
        agents::ensure_key(WORKER_AGENT_ID, password)?;
    }
    storage::upsert_rule(&input, chain_id)
}

/// 마지막 규칙을 지우면 명시 요청 시, 또는 위임장이 없을 때(명시 `false` 제외) 워커 키도 거둔다.
pub(super) fn delete_rule(
    rule_id: &str,
    revoke_key: Option<bool>,
    password: Option<String>,
) -> Result<bool, String> {
    if !crate::policy::worker::rule_id_ok(rule_id) {
        return Err(crate::i18n::tf!(
            "규칙 ID가 올바르지 않습니다: {rule_id}",
            "Invalid rule ID: {rule_id}"
        ));
    }
    let current = writable_or_fresh()?;
    let will_be_empty = current.rules.len() == 1 && current.rules[0].id == rule_id;
    // 마지막 규칙 삭제와 함께 키 회수를 명시하면 삭제 전에 먼저 회수해
    // `SEAL_NEEDS_UNLOCK` 재시도 시 키가 남는 문제를 막는다.
    if revoke_key == Some(true) && will_be_empty && has_worker_key_artifact() {
        revoke_worker_key_inner(password.clone())?;
    }
    let (removed, remaining) = storage::delete_rule(rule_id)?;
    super::reset_and_reconcile();
    if removed && remaining == 0 {
        match revoke_key {
            Some(true) => {
                if has_worker_key_artifact() {
                    revoke_worker_key_inner(password)?;
                }
            }
            Some(false) => {}
            None => {
                if !has_mandate_heads() {
                    // 잠긴 세션이면 회수하지 못해도 규칙 삭제는 유지한다(키는 상태 화면에 남는다).
                    let _ = revoke_worker_key_inner(password);
                }
            }
        }
    }
    Ok(removed)
}

#[tauri::command]
pub(crate) fn get_worker_rules() -> WorkerRulesView {
    status::rules_view()
}

#[tauri::command]
pub(crate) fn save_worker_rule(
    app: AppHandle,
    input: WorkerRuleInput,
    password: Option<String>,
) -> Result<WorkerRule, String> {
    let rule = save_rule(input, password)?;
    super::reset_and_reconcile();
    changed(&app);
    Ok(rule)
}

#[tauri::command]
pub(crate) fn delete_worker_rule(
    app: AppHandle,
    rule_id: String,
    revoke_key: Option<bool>,
    password: Option<String>,
) -> Result<bool, String> {
    let result = delete_rule(&rule_id, revoke_key, password);
    changed(&app);
    result
}

#[tauri::command]
pub(crate) fn set_worker_paused(app: AppHandle, paused: bool) -> Result<bool, String> {
    let now = storage::set_paused(paused)?;
    if now {
        super::reconcile();
    } else {
        super::reset_and_reconcile();
    }
    changed(&app);
    Ok(now)
}

#[tauri::command]
pub(crate) fn reset_worker_rules(app: AppHandle) -> Result<(), String> {
    if FINANCE_GATE.is_installing_or_restarting() {
        return Err(GateError::Restarting.user_message());
    }
    if matches!(FINANCE_GATE.phase(), Ok(GatePhase::Exiting) | Err(_)) {
        return Err(GateError::Exiting.user_message());
    }
    storage::invalidate_integrity_backoff();
    let result = {
        let _hold = super::Hold::new(HOLD_RESET);
        storage::reset_rules()
    };
    super::reset_and_reconcile();
    changed(&app);
    result
}

#[tauri::command]
pub(crate) fn ensure_worker_key(
    app: AppHandle,
    password: Option<String>,
) -> Result<String, String> {
    let address = agents::ensure_key(WORKER_AGENT_ID, password)?;
    super::reset_and_reconcile();
    changed(&app);
    Ok(address)
}

#[tauri::command]
pub(crate) fn revoke_worker_key(app: AppHandle, password: Option<String>) -> Result<(), String> {
    let result = revoke_worker_key_inner(password);
    super::reconcile();
    changed(&app);
    result
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_worker_mandate(
    app: AppHandle,
    password: Option<String>,
    budget: String,
    daily: String,
    sellers: Vec<String>,
    expires_days: u64,
    preserve_expires_at: bool,
    auto_per_tx: Option<String>,
) -> Result<MandateView, String> {
    agents::view::precheck_set_mandate(
        &budget,
        &daily,
        &sellers,
        expires_days,
        auto_per_tx.as_deref(),
    )?;
    // 키가 아직 없으면 최초 위임장 발급이 항상 비밀번호·신규 기간을 요구하므로 키부터 남기지 않는다.
    if agents::registered_address(WORKER_AGENT_ID).is_none() {
        if preserve_expires_at {
            return Err(crate::i18n::ts!(
                "편집하는 사이 AI 예산이 바뀌었습니다. 다시 열어 확인해 주십시오.",
                "The AI budget changed while editing. Reopen it and try again."
            )
            .into());
        }
        if password.is_none() {
            return Err(crate::seal::NEEDS_UNLOCK.into());
        }
    }
    agents::ensure_key(WORKER_AGENT_ID, password.clone())?;
    let view = agents::view::set_mandate(
        WORKER_AGENT_ID.into(),
        password,
        budget,
        daily,
        sellers,
        expires_days,
        preserve_expires_at,
        auto_per_tx,
    )?;
    super::reset_and_reconcile();
    changed(&app);
    Ok(view)
}

#[tauri::command]
pub(crate) fn end_worker_mandate(app: AppHandle, password: Option<String>) -> Result<(), String> {
    agents::view::end_mandate(WORKER_AGENT_ID.into(), password)?;
    super::reconcile();
    changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn run_worker_once(
    app: AppHandle,
    rule_id: String,
    headless: Option<bool>,
    fresh: Option<bool>,
    password: Option<String>,
) -> Result<WorkerRunRecord, String> {
    let (headless, fresh) = (headless.unwrap_or(false), fresh.unwrap_or(false));
    let record = tauri::async_runtime::spawn_blocking(move || {
        bridge::run_once_blocking(&CliSpawner, &rule_id, headless, fresh, password)
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("worker://run", &record);
    Ok(record)
}

#[tauri::command]
pub(crate) fn get_worker_runs(
    rule_id: Option<String>,
    limit: Option<usize>,
) -> Result<WorkerRunsView, String> {
    let runs = storage::read_runs(rule_id.as_deref(), limit)?;
    Ok(WorkerRunsView { runs })
}

#[tauri::command]
pub(crate) fn get_worker_status() -> WorkerStatusView {
    status::status_view(super::core())
}

#[tauri::command]
pub(crate) fn restart_worker(app: AppHandle) -> Result<WorkerStatusView, String> {
    storage::invalidate_integrity_backoff();
    super::restart();
    changed(&app);
    Ok(status::status_view(super::core()))
}

#[cfg(test)]
pub(crate) fn save_rule_for_test_paused() {
    storage::set_paused(true).unwrap();
}
