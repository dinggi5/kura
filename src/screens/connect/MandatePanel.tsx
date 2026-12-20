// AI 예산(위임장) 보기 — 쓴 금액·오늘·판매자·기간 넷만 보여 주고, 고치기·끝내기는 폼으로 넘긴다.

import { useState } from "react";
import { cn } from "@/lib/cn";
import type { AgentId, AgentUsage, AgentView, MandateView } from "@/lib/agentTypes";
import { day } from "@/lib/agents";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { MandateForm } from "./MandateForm";
import { UnresolvedNote } from "./LedgerRepair";

const pill = cn(
  "h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
  "bg-surface text-ink-700 hover:bg-surface-hover transition-colors duration-[var(--duration-base)]",
);

function Fact({ label, value, tone }: { label: string; value: string; tone?: "danger" }) {
  return (
    <div className="min-w-0">
      <p className="text-sm text-ink-500">{label}</p>
      <p className={cn("mt-0.5 text-md num tracking-tight truncate", tone === "danger" ? "text-danger" : "text-ink-900")}>{value}</p>
    </div>
  );
}

function usageFor(usage: AgentUsage[] | null, id: AgentId, m: MandateView): AgentUsage | null {
  return usage?.find((u) => u.agent === id && (u.mandate_id === m.stem || u.mandate_id === m.id)) ?? null;
}

export function MandatePanel({
  id,
  view,
  usage,
  onChanged,
}: {
  id: AgentId;
  view: AgentView;
  usage: AgentUsage[] | null;
  onChanged: () => void;
}) {
  const [mode, setMode] = useState<"view" | "edit" | "end">("view");
  const m = view.mandate;
  const done = () => {
    setMode("view");
    onChanged();
  };

  return (
    <section className="space-y-3">
      <h3 className="text-md font-semibold tracking-tight text-ink-900">{t("AI 예산", "AI budget")}</h3>
      {mode !== "view" ? (
        <MandateForm id={id} view={view} ending={mode === "end"} onCancel={() => setMode("view")} onDone={done} />
      ) : m ? (
        <MandateFacts
          id={id}
          m={m}
          usage={usageFor(usage, id, m)}
          onEdit={() => setMode("edit")}
          onEnd={() => setMode("end")}
          onChanged={onChanged}
        />
      ) : (
        <>
          <p className={cn("text-sm leading-relaxed", view.mandate_error ? "text-danger" : "text-ink-500")}>
            {view.mandate_error ??
              t("정해 두면 그 밖의 결제는 묻지 않고 막아요.", "Set one and anything outside it is refused without asking.")}
          </p>
          <button type="button" onClick={() => setMode("edit")} className={pill}>
            {t("AI 예산 정하기", "Set an AI budget")}
          </button>
        </>
      )}
    </section>
  );
}

function MandateFacts({
  id,
  m,
  usage,
  onEdit,
  onEnd,
  onChanged,
}: {
  id: AgentId;
  m: MandateView;
  usage: AgentUsage | null;
  onEdit: () => void;
  onEnd: () => void;
  onChanged: () => void;
}) {
  const expired = m.expires_at > 0 && m.expires_at * 1000 <= Date.now();
  const used = usage ? fmtExact(usage.used) : "—";
  const today = usage ? fmtExact(usage.used_today) : "—";
  return (
    <>
      <div className="grid grid-cols-2 gap-x-6 gap-y-4 px-5 py-4 rounded-[var(--radius-card)] bg-surface">
        <Fact label={t("예산 (USDC)", "Budget (USDC)")} value={`${used} / ${fmtExact(m.budget)}`} />
        <Fact
          label={t("오늘", "Today")}
          value={m.daily === "0" ? t(`${today} · 한도 없음`, `${today} · no cap`) : `${today} / ${fmtExact(m.daily)}`}
        />
        <Fact label={t("판매자", "Sellers")} value={m.sellers.length === 0 ? t("제한 없음", "Any") : t(`${m.sellers.length}곳`, `${m.sellers.length}`)} />
        <Fact
          label={t("기간", "Until")}
          value={expired ? t("끝났어요", "Ended") : m.expires_at === 0 ? t("끝 없음", "No end") : day(m.expires_at)}
          tone={expired ? "danger" : undefined}
        />
      </div>
      {m.sellers.length > 0 && (
        <ul className="space-y-0.5">
          {m.sellers.map((s) => (
            <li key={s} className="font-mono text-sm text-ink-500 break-all">{s}</li>
          ))}
        </ul>
      )}
      {m.stale && (
        <p role="alert" className="text-sm leading-relaxed text-danger">
          {t("다시 등록해 키가 바뀌었어요. 이 AI 예산은 옛 키에 묶여 있어 지금은 결제를 모두 막아요. 고쳐서 다시 서명하세요.",
            "The key changed when you registered again. This budget is tied to the old key, so every payment is refused. Edit it to sign again.")}
        </p>
      )}
      {usage && usage.unresolved !== "0" && <UnresolvedNote id={id} amount={usage.unresolved} onChanged={onChanged} />}
      {expired && (
        <p role="alert" className="text-sm leading-relaxed text-danger">
          {t("기간이 끝나 이 AI의 결제를 모두 막고 있어요.", "It has ended, so every payment from this AI is refused.")}
        </p>
      )}
      <div className="flex items-center gap-2">
        <button type="button" onClick={onEdit} className={pill}>{t("고치기", "Edit")}</button>
        <button type="button" onClick={onEnd} className={pill}>{t("끝내기", "End")}</button>
        <span className="ml-auto text-sm text-ink-500 truncate">{t(`${day(m.issued_at)} 서명`, `Signed ${day(m.issued_at)}`)}</span>
      </div>
    </>
  );
}
