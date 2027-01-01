// 워커 규칙 시트의 입력 초안 ↔ 저장 입력 변환과 검증(순수 함수).
// 경계값은 packages/kura-shared/src/worker 의 상수와 맞춘다.

import type { NotifyPolicy, WorkerHttpMethod, WorkerRule, WorkerRuleInput, WorkerTarget } from "./worker";

export const MIN_INTERVAL_MIN = 12;
export const MAX_INTERVAL_MIN = 30 * 24 * 60;
export const MAX_RULE_NAME_CHARS = 64;
const MAX_BODY_BYTES = 16 * 1024;

export type DraftService = {
  id: string;
  name: string;
  method: string;
  approx_usdc: string;
  sample_body: string | null;
};

export type RuleDraft = {
  name: string;
  enabled: boolean;
  serviceId: string;
  /** 주소를 직접 지정한 규칙은 대상을 바꾸지 않고 그대로 보존한다. */
  fixedTarget: WorkerTarget | null;
  method: WorkerHttpMethod;
  body: string;
  manual: boolean;
  minutes: string;
  maxPrice: string;
  notify: NotifyPolicy;
};

export type DraftField = "service" | "name" | "minutes" | "maxPrice" | "body";

const PRICE_RE = /^(?:0|[1-9]\d{0,5})(?:\.\d{1,6})?$/;

export function validMaxPrice(raw: string): boolean {
  return PRICE_RE.test(raw) && /[1-9]/.test(raw);
}

export function serviceMethod(service: Pick<DraftService, "method"> | undefined): WorkerHttpMethod | null {
  const m = service?.method.trim().toUpperCase();
  return m === "GET" || m === "POST" ? m : null;
}

/** 서비스를 고르면 이름·메서드·본문·상한을 그 서비스 값으로 채운다(직접 고친 이름은 유지). */
export function applyService(draft: RuleDraft, next: DraftService, prev?: DraftService): RuleDraft {
  const approx = next.approx_usdc.trim();
  return {
    ...draft,
    serviceId: next.id,
    fixedTarget: null,
    name: !draft.name.trim() || draft.name === prev?.name
      ? [...next.name].slice(0, MAX_RULE_NAME_CHARS).join("")
      : draft.name,
    method: serviceMethod(next) ?? "GET",
    body: next.sample_body ?? "",
    maxPrice: validMaxPrice(approx) ? approx : "",
  };
}

export function newDraft(service: DraftService | undefined, manual: boolean): RuleDraft {
  const blank: RuleDraft = {
    name: "", enabled: true, serviceId: "", fixedTarget: null, method: "GET", body: "",
    manual, minutes: "60", maxPrice: "", notify: "on_change",
  };
  return service ? applyService(blank, service) : blank;
}

export function draftFromRule(rule: WorkerRule, service: DraftService | undefined): RuleDraft {
  const target = rule.target;
  return {
    name: rule.name,
    enabled: rule.enabled,
    serviceId: target.kind === "service" ? target.service_id : "",
    fixedTarget: target.kind === "url" ? target : null,
    method: target.method ?? serviceMethod(service) ?? "GET",
    body: target.body == null ? "" : JSON.stringify(target.body, null, 2),
    manual: rule.trigger.kind === "manual",
    minutes: rule.trigger.kind === "interval" ? String(rule.trigger.every_secs / 60) : "60",
    maxPrice: rule.max_price_usdc,
    notify: rule.notify,
  };
}

function parseBody(raw: string): { ok: true; value?: Record<string, unknown> } | { ok: false } {
  if (!raw.trim()) return { ok: true };
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== "object" || value === null || Array.isArray(value)) return { ok: false };
    if (new TextEncoder().encode(JSON.stringify(value)).length > MAX_BODY_BYTES) return { ok: false };
    return { ok: true, value: value as Record<string, unknown> };
  } catch {
    return { ok: false };
  }
}

export function draftErrors(d: RuleDraft): DraftField[] {
  const out: DraftField[] = [];
  if (!d.fixedTarget && !d.serviceId) out.push("service");
  const name = [...d.name.trim()].length;
  if (name < 1 || name > MAX_RULE_NAME_CHARS) out.push("name");
  const minutes = Number(d.minutes);
  if (!d.manual && (!/^\d{1,6}$/.test(d.minutes.trim()) || minutes < MIN_INTERVAL_MIN || minutes > MAX_INTERVAL_MIN)) {
    out.push("minutes");
  }
  if (!validMaxPrice(d.maxPrice.trim())) out.push("maxPrice");
  if (!d.fixedTarget && d.method === "POST" && !parseBody(d.body).ok) out.push("body");
  return out;
}

/** 검증을 통과한 초안만 저장 입력으로 바꾼다. 오류가 있으면 null. */
export function draftToInput(d: RuleDraft, chainId: number, original?: WorkerRule): WorkerRuleInput | null {
  if (draftErrors(d).length > 0) return null;
  const body = d.method === "POST" ? parseBody(d.body) : { ok: true as const };
  const target: WorkerTarget = d.fixedTarget ?? {
    kind: "service",
    service_id: d.serviceId,
    method: d.method,
    ...(body.ok && body.value ? { body: body.value } : {}),
  };
  return {
    ...(original ? { id: original.id, memo: original.memo ?? "" } : {}),
    name: d.name.trim(),
    // 꺼짐은 예약에만 뜻이 있다. 직접 실행 규칙을 꺼진 채로 남기지 않는다.
    enabled: d.manual || d.enabled,
    chain_id: original?.chain_id ?? chainId,
    trigger: d.manual ? { kind: "manual" } : { kind: "interval", every_secs: Number(d.minutes) * 60 },
    target,
    max_price_usdc: d.maxPrice.trim(),
    notify: d.notify,
  };
}
