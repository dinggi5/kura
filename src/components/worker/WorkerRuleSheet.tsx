// 워커 규칙 생성·편집 시트 — 대상 서비스, 주기, 1회 가격 상한, 알림을 정한다.

import { useRef, useState, type ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { cancelled, friendlyError, withSealPassword } from "@/lib/agents";
import type { ServiceEntry } from "@/lib/catalog";
import { cn } from "@/lib/cn";
import { runnableMethod } from "@/lib/commandBar";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { workerApi, type NotifyPolicy, type WorkerRule } from "@/lib/worker";
import {
  applyService, draftErrors, draftFromRule, draftToInput, MAX_RULE_NAME_CHARS, newDraft, serviceMethod,
  type DraftField, type RuleDraft,
} from "@/lib/workerRuleDraft";
import { FieldHint, inputBase, primaryBtn, secondaryBtn, Switch } from "@/components/ui";
import { useSealContext } from "@/screens/wallet/useSeal";
import { WorkerSheetFrame } from "./WorkerSheetFrame";

const PRESETS = ["60", "360", "1440"];
const ERROR_TEXT: Record<DraftField, string> = {
  service: t("서비스를 고르십시오.", "Pick a service."),
  name: t("이름을 1~64자로 입력하십시오.", "Enter a name of 1–64 characters."),
  minutes: t("12분에서 43,200분(30일) 사이 정수로 입력하십시오.", "Enter whole minutes from 12 to 43,200 (30 days)."),
  maxPrice: t("0보다 큰 USDC 금액을 소수 6자리 이내로 입력하십시오.", "Enter a USDC amount above 0, up to 6 decimals."),
  body: t("JSON 객체로 입력하십시오.", "Enter a JSON object."),
};

export function WorkerRuleSheet({
  rule, serviceId, runAfterSave, services, chainId, lastRule, onSaved, onClose,
}: {
  rule?: WorkerRule;
  serviceId?: string;
  runAfterSave?: boolean;
  services: ServiceEntry[];
  chainId: number;
  /** 하나 남은 규칙이면 지울 때 워커 키도 함께 거둔다. */
  lastRule: boolean;
  onSaved: (saved: WorkerRule | null) => void;
  onClose: () => void;
}) {
  const seal = useSealContext();
  // 시트를 여는 순간의 네트워크에 묶어, 편집 중 전환돼도 다른 네트워크 규칙으로 저장하지 않는다.
  const [ruleChain] = useState(rule?.chain_id ?? chainId);
  const choices = services.filter((s) => s.chain_id === ruleChain && runnableMethod(s.method));
  const byId = (id: string) => choices.find((s) => s.id === id);
  const [d, setD] = useState<RuleDraft>(() =>
    rule
      ? draftFromRule(rule, byId(rule.target.kind === "service" ? rule.target.service_id : ""))
      : newDraft(byId(serviceId ?? ""), Boolean(runAfterSave)));
  const [custom, setCustom] = useState(() => !PRESETS.includes(d.minutes));
  const [shown, setShown] = useState<ReadonlySet<DraftField>>(new Set());
  const [busy, setBusy] = useState<"save" | "delete" | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const lock = useRef(false);

  const errors = draftErrors(d);
  const set = (patch: Partial<RuleDraft>) => { setD((x) => ({ ...x, ...patch })); setError(null); };
  const touch = (f: DraftField) => setShown((x) => new Set(x).add(f));
  const hint = (f: DraftField) => shown.has(f) && errors.includes(f) && <FieldHint>{ERROR_TEXT[f]}</FieldHint>;
  const service = byId(d.serviceId);

  async function guarded(kind: "save" | "delete", fn: () => Promise<WorkerRule | null>) {
    if (lock.current) return;
    lock.current = true;
    setBusy(kind);
    setError(null);
    try {
      const saved = await fn();
      onClose();
      onSaved(saved);
    } catch (e) {
      if (e !== cancelled) setError(friendlyError(e, seal.block));
    } finally {
      lock.current = false;
      setBusy(null);
    }
  }

  function save() {
    const input = draftToInput(d, ruleChain, rule);
    if (!input) return setShown(new Set(errors));
    void guarded("save", () =>
      withSealPassword(seal.ask, t("자동화 규칙 저장", "Save automation rule"), (pw) => workerApi.saveRule(input, pw)));
  }

  function remove() {
    if (!rule) return;
    void guarded("delete", async () => {
      await withSealPassword(seal.ask, t("자동화 규칙 삭제", "Delete automation rule"), (pw) =>
        workerApi.deleteRule(rule.id, lastRule ? true : null, pw));
      return null;
    });
  }

  return (
    <WorkerSheetFrame
      title={rule ? t("규칙 편집", "Edit rule") : t("규칙 만들기", "New rule")}
      busy={busy !== null}
      onClose={onClose}
    >
      <form onSubmit={(e) => { e.preventDefault(); save(); }}>
        <fieldset disabled={busy !== null} className="min-w-0 space-y-5">
          {d.fixedTarget?.kind === "url" ? (
            <Field label={t("주소", "URL")}>
              <p className="font-mono text-sm text-ink-700 break-all">{d.fixedTarget.url}</p>
            </Field>
          ) : (
            <label className="block">
              <Label>{t("서비스", "Service")}</Label>
              <select
                value={service ? d.serviceId : ""}
                onChange={(e) => {
                  const next = byId(e.target.value);
                  if (next) {
                    setError(null);
                    setD((x) => applyService(x, next, byId(x.serviceId)));
                  }
                }}
                onBlur={() => touch("service")}
                className={cn(inputBase, "text-md")}
              >
                <option value="" disabled>
                  {choices.length > 0
                    ? t("서비스 선택", "Choose a service")
                    : t("이 네트워크에 서비스가 없습니다", "No services on this network")}
                </option>
                {choices.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
              </select>
              {hint("service")}
            </label>
          )}

          <label className="block">
            <Label>{t("이름", "Name")}</Label>
            <input value={d.name} maxLength={MAX_RULE_NAME_CHARS * 2} onChange={(e) => set({ name: e.target.value })}
              onBlur={() => touch("name")} className={cn(inputBase, "text-md")} />
            {hint("name")}
          </label>

          {/* 저장과 동시에 실행할 때 주기까지 정하면 데몬의 첫 예약 실행과 겹쳐 두 번 결제할 수 있다. */}
          {!runAfterSave && <Field label={t("주기", "Schedule")}>
            <Chips
              label={t("주기", "Schedule")}
              value={d.manual ? "manual" : custom ? "custom" : d.minutes}
              options={[
                ["manual", t("직접 실행", "Manual")],
                ["60", t("1시간", "1 hour")],
                ["360", t("6시간", "6 hours")],
                ["1440", t("하루", "Daily")],
                ["custom", t("직접 입력", "Custom")],
              ]}
              onChange={(v) => {
                setCustom(v === "custom");
                set(v === "manual" ? { manual: true } : { manual: false, ...(v === "custom" ? {} : { minutes: v }) });
              }}
            />
            {!d.manual && custom && (
              <input value={d.minutes} inputMode="numeric" aria-label={t("주기(분)", "Interval in minutes")}
                placeholder={t("분", "Minutes")} onChange={(e) => set({ minutes: e.target.value })}
                onBlur={() => touch("minutes")} className={cn(inputBase, "mt-2 text-md num")} />
            )}
            {!d.manual && hint("minutes")}
            {!d.manual && (
              <p className="mt-1.5 text-sm text-ink-500">
                {t("자율 결제가 잠겨 있으면 다음에 열 때 이어서 실행합니다.", "If autopay is locked, the run waits until you unlock it.")}
              </p>
            )}
          </Field>}

          <label className="block">
            <Label>{t("1회 가격 상한 (USDC)", "Price limit per run (USDC)")}</Label>
            <input value={d.maxPrice} inputMode="decimal" placeholder="0.01" onChange={(e) => set({ maxPrice: e.target.value })}
              onBlur={() => touch("maxPrice")} className={cn(inputBase, "text-md num")} />
            {hint("maxPrice")}
            {service?.approx_usdc && (
              <p className="mt-1.5 text-sm text-ink-500 num">
                {t(`예상 가격 ${fmtExact(service.approx_usdc)} USDC`, `Estimated price ${fmtExact(service.approx_usdc)} USDC`)}
              </p>
            )}
          </label>

          {!d.fixedTarget && service && serviceMethod(service) === null && (
            <Field label={t("요청 방식", "Request method")}>
              <Chips label={t("요청 방식", "Request method")} value={d.method}
                options={[["GET", "GET"], ["POST", "POST"]]} onChange={(method) => set({ method })} />
            </Field>
          )}
          {!d.fixedTarget && d.method === "POST" && (
            <label className="block">
              <Label>{t("요청 내용 (JSON)", "Request body (JSON)")}</Label>
              <textarea value={d.body} rows={4} spellCheck={false} onChange={(e) => set({ body: e.target.value })}
                onBlur={() => touch("body")} className={cn(inputBase, "h-auto py-2.5 font-mono text-sm resize-none")} />
              {hint("body")}
            </label>
          )}

          <Field label={t("알림", "Notifications")}>
            <Chips<NotifyPolicy>
              label={t("알림", "Notifications")}
              value={d.notify}
              options={[
                ["on_change", t("바뀔 때", "On change")],
                ["always", t("항상", "Always")],
                ["error_only", t("문제가 있을 때", "Problems only")],
              ]}
              onChange={(notify) => set({ notify })}
            />
          </Field>

          {rule && !d.manual && (
            <div className="flex items-center justify-between gap-3">
              <span className="text-md text-ink-700">{t("예약 실행", "Scheduled runs")}</span>
              <Switch checked={d.enabled} onToggle={() => set({ enabled: !d.enabled })} label={t("예약 실행", "Scheduled runs")} />
            </div>
          )}

          {error && <p role="alert" className="text-sm leading-relaxed text-danger break-words">{error}</p>}

          {confirming ? (
            <div className="space-y-3">
              <p className="text-sm leading-relaxed text-ink-700">
                {lastRule
                  ? t("마지막 규칙입니다. 워커 키도 함께 거두며 워커 예산은 더 쓸 수 없습니다.", "This is the last rule. The worker key is revoked too, and its budget stops working.")
                  : t("이 규칙을 지웁니다. 실행 기록은 남습니다.", "This deletes the rule. Past runs are kept.")}
              </p>
              <div className="grid grid-cols-2 gap-2">
                <button type="button" className={cn(secondaryBtn, "h-11")} onClick={() => setConfirming(false)}>{t("취소", "Cancel")}</button>
                <button type="button" className={cn(secondaryBtn, "h-11 text-danger font-semibold")} onClick={remove}>
                  {busy === "delete" ? <Loader2 size={15} className="animate-spin" /> : t("삭제", "Delete")}
                </button>
              </div>
            </div>
          ) : (
            <div className="space-y-2">
              <button type="submit" className={primaryBtn}>
                {busy === "save"
                  ? <Loader2 size={15} className="animate-spin" />
                  : runAfterSave ? t("저장하고 실행", "Save and run") : t("저장", "Save")}
              </button>
              {rule && (
                <button type="button" onClick={() => setConfirming(true)} className={cn(secondaryBtn, "w-full text-danger")}>
                  {t("규칙 삭제", "Delete rule")}
                </button>
              )}
            </div>
          )}
        </fieldset>
      </form>
    </WorkerSheetFrame>
  );
}

function Label({ children }: { children: ReactNode }) {
  return <span className="block mb-1.5 text-sm text-ink-500">{children}</span>;
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return <div><Label>{label}</Label>{children}</div>;
}

function Chips<T extends string>({ label, value, options, onChange }: {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (value: T) => void;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-1.5">
      {options.map(([v, text]) => (
        <button key={v} type="button" role="radio" aria-checked={v === value} onClick={() => onChange(v)}
          className={cn(
            "h-9 px-3.5 rounded-[var(--radius-pill)] text-md transition-colors duration-[var(--duration-fast)]",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40",
            v === value ? "bg-ok-tint text-ok font-medium" : "bg-surface text-ink-700 hover:bg-surface-hover",
          )}>
          {text}
        </button>
      ))}
    </div>
  );
}
