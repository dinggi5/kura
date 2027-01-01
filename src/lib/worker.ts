// 자동화 워커 커맨드·이벤트 바인딩과 표시 문구. Rust `src-tauri/src/worker` 의 직렬화와 필드가 일치해야 한다.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AgentUsage, MandateView } from "./agentTypes";
import { fmtExact } from "./format";
import { locale, t } from "./i18n";

export const WORKER_AGENT = "kura-worker";

export type WorkerHttpMethod = "GET" | "POST";
export type NotifyPolicy = "always" | "on_change" | "error_only";
export type WorkerTrigger = { kind: "interval"; every_secs: number } | { kind: "manual" };
export type WorkerTarget =
  | { kind: "service"; service_id: string; method?: WorkerHttpMethod; body?: unknown }
  | { kind: "url"; url: string; method: WorkerHttpMethod; body?: unknown };

export type WorkerRule = {
  id: string;
  name: string;
  enabled: boolean;
  chain_id: number;
  trigger: WorkerTrigger;
  target: WorkerTarget;
  max_price_usdc: string;
  notify: NotifyPolicy;
  memo?: string;
  created_at: number;
  updated_at: number;
};

export type WorkerRuleInput = Omit<WorkerRule, "id" | "created_at" | "updated_at"> & { id?: string };

export type WorkerRulesView = {
  paused: boolean;
  rules: WorkerRule[];
  integrity_ok: boolean;
  integrity_error: string | null;
  chain_id: number;
};

export type WorkerRunStatus = "ok" | "skipped_price" | "paused_locked" | "blocked" | "uncertain" | "error";

export type WorkerRunRecord = {
  run_id: string;
  rule_id: string;
  rule_name: string;
  chain_id: number;
  trigger: "scheduled" | "manual";
  started_at: number;
  finished_at: number;
  status: WorkerRunStatus;
  http_status?: number;
  paid_usdc?: string;
  quoted_usdc?: string;
  settlement_tx?: string;
  body_sha256?: string;
  changed: boolean;
  should_notify: boolean;
  summary: string;
  detail: string;
};

export type WorkerState =
  | "stopped" | "paused" | "locked" | "integrity_broken" | "key_missing"
  | "binary_missing" | "running" | "backoff" | "failed";

export type WorkerStatusView = {
  state: WorkerState;
  pid: number | null;
  started_at: number | null;
  consecutive_failures: number;
  max_retries: number;
  retry_at: number | null;
  last_error: string | null;
  paused: boolean;
  integrity_ok: boolean;
  integrity_error: string | null;
  chain_id: number;
  total_rules: number;
  active_rules: number;
  next_due_at: number | null;
  /** 결과 불명이 이어져 예약 실행을 멈춘 규칙 ID. */
  halted_rules: string[];
  key_registered: boolean;
  key_file: boolean;
  key_address: string | null;
  alive: boolean;
  keyed: boolean;
  mandate: MandateView | null;
  mandate_error: string | null;
  mandate_usage: AgentUsage | null;
  autopay_ready: boolean;
  run_once_active: boolean;
};

export type WorkerMandateInput = {
  password: string;
  budget: string;
  daily: string;
  sellers: string[];
  expiresDays: number;
  preserveExpiresAt: boolean;
  autoPerTx: string;
};

type Password = string | null;

export const workerApi = {
  rules: () => invoke<WorkerRulesView>("get_worker_rules"),
  saveRule: (input: WorkerRuleInput, password: Password) =>
    invoke<WorkerRule>("save_worker_rule", { input, password }),
  deleteRule: (ruleId: string, revokeKey: boolean | null, password: Password) =>
    invoke<boolean>("delete_worker_rule", { ruleId, revokeKey, password }),
  setPaused: (paused: boolean) => invoke<boolean>("set_worker_paused", { paused }),
  resetRules: () => invoke<void>("reset_worker_rules"),
  ensureKey: (password: Password) => invoke<string>("ensure_worker_key", { password }),
  revokeKey: (password: Password) => invoke<void>("revoke_worker_key", { password }),
  setMandate: (input: WorkerMandateInput) => invoke<MandateView>("set_worker_mandate", input),
  endMandate: (password: string) => invoke<void>("end_worker_mandate", { password }),
  /** 사람이 누른 실행이므로 무인 전용(headless)으로 돌리지 않아 필요하면 승인 창이 뜬다. */
  runOnce: (ruleId: string, password: Password) =>
    invoke<WorkerRunRecord>("run_worker_once", { ruleId, headless: false, fresh: false, password }),
  runs: (limit: number) => invoke<{ runs: WorkerRunRecord[] }>("get_worker_runs", { ruleId: null, limit }),
  status: () => invoke<WorkerStatusView>("get_worker_status"),
  restart: () => invoke<WorkerStatusView>("restart_worker"),
};

/** 워커 이벤트 3종을 구독한다. 상태 이벤트는 본문을 그대로 넘기고 나머지는 다시 읽게 한다. */
export function subscribeWorker(on: {
  status: (view: WorkerStatusView) => void;
  changed: () => void;
}): () => void {
  let active = true;
  const unsubs: (() => void)[] = [];
  const bind = (p: Promise<() => void>) => {
    void p.then((unlisten) => {
      if (active) unsubs.push(unlisten);
      else unlisten();
    }).catch(() => {});
  };
  bind(listen<WorkerStatusView>("worker://status", (e) => { if (active) on.status(e.payload); }));
  bind(listen<WorkerRunRecord>("worker://run", () => { if (active) on.changed(); }));
  bind(listen("worker://changed", () => { if (active) on.changed(); }));
  return () => {
    active = false;
    for (const off of unsubs.splice(0)) off();
  };
}

export function runStatusLabel(s: WorkerRunStatus): string {
  return {
    ok: t("완료", "Done"),
    skipped_price: t("가격 초과로 건너뜀", "Skipped: over price"),
    paused_locked: t("보류", "On hold"),
    blocked: t("차단", "Blocked"),
    uncertain: t("결과 불명", "Result unknown"),
    error: t("오류", "Error"),
  }[s];
}

export function isRunFailure(s: WorkerRunStatus): boolean {
  return s === "blocked" || s === "uncertain" || s === "error";
}

/** 실패 요약은 고정 문구라 원인은 detail 에만 있다. 내부 접두사는 떼고 보여 준다. */
export function runReason(r: WorkerRunRecord): string {
  const detail = r.detail.replace(/^HEADLESS_[A-Z_]+:\s*/, "").trim();
  // 결제된 뒤의 실패는 «결제했다»는 요약이 더 중요하다.
  const cause = isRunFailure(r.status) && r.status !== "uncertain" && !r.paid_usdc && detail;
  return cause || r.summary;
}

export function intervalLabel(secs: number): string {
  const unit = (n: number, ko: string, en: string) =>
    n === 1 ? t(`1${ko}마다`, `Every ${en}`) : t(`${n}${ko}마다`, `Every ${n} ${en}s`);
  if (secs % 86_400 === 0) return unit(secs / 86_400, "일", "day");
  if (secs % 3_600 === 0) return unit(secs / 3_600, "시간", "hour");
  return unit(Math.round(secs / 60), "분", "minute");
}

export function ruleMeta(rule: WorkerRule): string {
  const when = !rule.enabled
    ? t("꺼짐", "Off")
    : rule.trigger.kind === "manual"
      ? t("직접 실행", "Manual")
      : intervalLabel(rule.trigger.every_secs);
  const cap = fmtExact(rule.max_price_usdc);
  return t(`${when} · 최대 ${cap} USDC`, `${when} · up to ${cap} USDC`);
}

/** 다음 예정 시각. 오늘이면 시각만, 아니면 날짜까지 적는다. */
export function fmtDue(ts: number, nowMs = Date.now()): string {
  if (ts * 1000 <= nowMs) return t("곧", "soon");
  const due = new Date(ts * 1000);
  const sameDay = due.toDateString() === new Date(nowMs).toDateString();
  const time: Intl.DateTimeFormatOptions = { hour: "2-digit", minute: "2-digit" };
  return due.toLocaleString(locale(), sameDay ? time : { month: "short", day: "numeric", ...time });
}
