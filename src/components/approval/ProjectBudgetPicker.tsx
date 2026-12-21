// 승인 범위 선택 — «이 결제만» 또는 «프로젝트 전체»(예산을 열거나 늘린다).
// 열린 예산이 승인 창을 보는 사이 바뀌면 검토한 값과 달라지므로 입력·비밀번호를 기본값으로 되돌린다.

import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import type { ProjectView } from "@/lib/agentTypes";
import { fmtExact, formatBaseUnits, parseBaseUnits } from "@/lib/format";
import { inputBase } from "@/components/ui";
import { t } from "@/lib/i18n";

const FLOOR = 200_000n; // 0.20 USDC

export type BudgetMode = "once" | "project";

export function useProjectBudget(amount: string, open: ProjectView | null, onReset: () => void) {
  const need = parseBaseUnits(amount, 6);
  const spent = open ? parseBaseUnits(open.spent, 6) ?? 0n : 0n;
  const min = need != null ? need + spent : null;
  const fresh = () => {
    if (min == null) return "";
    const cur = open ? parseBaseUnits(open.budget, 6) ?? 0n : 0n;
    let want = cur > min ? cur : min;
    if (!open && want < FLOOR) want = FLOOR;
    return formatBaseUnits(want, 6);
  };
  const [mode, setMode] = useState<BudgetMode>("once");
  const [budget, setBudget] = useState(fresh);
  const [reset, setReset] = useState(false);
  const touched = useRef(false);
  const sig = open ? JSON.stringify([open.project, open.agent, open.chain_id, open.budget, open.spent]) : "";
  const seen = useRef(sig);
  useEffect(() => {
    if (seen.current === sig) return;
    seen.current = sig;
    if (touched.current || mode === "project") {
      onReset();
      setReset(mode === "project");
    }
    touched.current = false;
    setBudget(fresh());
    // fresh 는 sig 로 정해지는 값만 읽는다.
  }, [sig]); // eslint-disable-line react-hooks/exhaustive-deps

  const units = parseBaseUnits(budget, 6);
  const bad = mode === "project" && (units == null || units === 0n || min == null || units < min);
  const change = (v: string) => {
    touched.current = true;
    setReset(false);
    setBudget(v);
  };
  return {
    mode, setMode, budget, bad, reset, change,
    /** 승인 커맨드로 보낼 값(«이 결제만» 이면 없음). */
    value: mode === "project" ? budget.trim() : undefined,
  };
}

export function ProjectBudgetPicker({
  project,
  open,
  state,
  busy,
}: {
  project: string;
  open: ProjectView | null;
  state: ReturnType<typeof useProjectBudget>;
  busy: boolean;
}) {
  const { mode, setMode, budget, bad, reset, change } = state;
  const shown = parseBaseUnits(budget, 6) != null ? fmtExact(budget.trim()) : "—";
  const tiles: { m: BudgetMode; title: string; sub: string }[] = [
    {
      m: "once",
      title: t("이 결제만", "Just this one"),
      sub: open ? t("열린 예산은 그대로", "Open budget stays") : t("다음에도 물어봅니다", "Asks again next time"),
    },
    {
      m: "project",
      title: t("프로젝트 전체", "Whole project"),
      sub: open
        ? t(`총 ${shown} · 쓴 ${fmtExact(open.spent)} 포함`, `${shown} total · ${fmtExact(open.spent)} spent`)
        : t(`${shown} USDC까지`, `Up to ${shown} USDC`),
    },
  ];
  return (
    <section className="space-y-2.5">
      <p className="text-sm text-ink-500 truncate" title={project}>
        {t(`프로젝트 «${project}»`, `Project “${project}”`)}
      </p>
      <div role="radiogroup" aria-label={t("승인 범위", "Approval scope")} className="grid grid-cols-2 gap-2">
        {tiles.map(({ m, title, sub }) => (
          <button
            key={m}
            type="button"
            role="radio"
            aria-checked={mode === m}
            disabled={busy}
            onClick={() => setMode(m)}
            className={cn(
              "text-left px-3.5 py-3 rounded-[var(--radius-control)] transition-colors duration-[var(--duration-fast)]",
              mode === m ? "bg-ok-tint" : "bg-surface hover:bg-surface-hover",
            )}
          >
            <b className={cn("block text-md font-semibold tracking-tight", mode === m ? "text-ok" : "text-ink-900")}>{title}</b>
            <span className="block mt-0.5 text-sm text-ink-500 num truncate">{sub}</span>
          </button>
        ))}
      </div>
      {mode === "project" && (
        <>
          <label className="relative block">
            <input
              value={budget}
              onChange={(e) => change(e.target.value)}
              inputMode="decimal"
              disabled={busy}
              aria-label={t("프로젝트 예산", "Project budget")}
              className={cn(inputBase, "num text-md pr-20")}
            />
            <span aria-hidden className="pointer-events-none absolute right-3.5 top-1/2 -translate-y-1/2 text-sm text-ink-500">
              {t("USDC까지", "USDC max")}
            </span>
          </label>
          {(bad || reset) && (
            <p className={cn("text-sm leading-snug", bad ? "text-danger" : "text-ink-500")}>
              {bad
                ? open
                  ? t("이미 쓴 금액과 이번 결제를 합친 금액 이상을 넣어 주십시오.", "Enter at least what's spent plus this payment.")
                  : t("이번 결제 금액 이상을 넣어 주십시오.", "Enter at least this payment's amount.")
                : t("그 사이 예산이 바뀌어 기본값으로 되돌렸습니다.", "The budget changed meanwhile, so this was reset.")}
            </p>
          )}
          <p className="text-sm leading-snug text-ink-500">
            {t("자율 결제가 켜져 있는 동안, 이 예산 안에서 승인한 판매자에게 하는 같은 AI의 결제는 묻지 않습니다.",
              "While autopay is on, this AI's payments to sellers you approved go through without asking, within this budget.")}
          </p>
        </>
      )}
    </section>
  );
}
