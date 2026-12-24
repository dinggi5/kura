// AI 예산(위임장) 현황 — 예산 · 오늘 · 자율 건당 · 판매자 · 기간을 보여 주고, 수정·종료는 폼으로 넘긴다.

import { useState } from "react";
import { cn } from "@/lib/cn";
import type { AgentId, AgentUsage, AgentView, MandateView } from "@/lib/agentTypes";
import { day } from "@/lib/agents";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import { MandateForm } from "./MandateForm";
import { UnresolvedNote } from "./LedgerRepair";

const pill = cn(
  "h-9 px-4 rounded-[var(--radius-pill)] text-md font-medium tracking-tight",
  "bg-surface text-ink-700 hover:bg-surface-hover hover:text-ink-900 transition-colors duration-[var(--duration-base)]",
);

function Fact({ label, value, tone }: { label: string; value: string; tone?: "danger" }) {
  return (
    <div className="min-w-0">
      <p className="text-sm text-ink-500">{label}</p>
      <p className={cn("mt-1.5 text-lg font-semibold num tracking-tight truncate", tone === "danger" ? "text-danger" : "text-ink-900")}>
        {value}
      </p>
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
    <section>
      <h3 className="mb-3 text-sm font-semibold text-ink-500">{t("AI 예산", "AI budget")}</h3>
      {view.mandate_error && (
        <p role="alert" className="mb-3 text-sm leading-relaxed text-danger break-words">
          {view.mandate_error}
        </p>
      )}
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
          {/* 확인하지 못한 판은 새로 서명해 사슬을 다시 시작하는 것이 복구 경로라 버튼은 늘 둔다. */}
          {!view.mandate_error && (
            <p className="mb-4 text-md leading-relaxed text-ink-500">
              {t("AI 예산이 없습니다. 필요하면 예산을 정하십시오.", "No AI budget. Set one if you need it.")}
            </p>
          )}
          <button type="button" onClick={() => setMode("edit")} className={pill}>
            {view.mandate_error ? t("AI 예산 다시 정하기", "Set the AI budget again") : t("AI 예산 정하기", "Set an AI budget")}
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
      <div className="grid grid-cols-2 min-[720px]:grid-cols-3 gap-x-6 gap-y-5">
        <Fact label={t("예산 (USDC)", "Budget (USDC)")} value={`${used} / ${fmtExact(m.budget)}`} />
        <Fact label={t("오늘", "Today")} value={m.daily === "0" ? t(`${today} · 한도 없음`, `${today} · no cap`) : `${today} / ${fmtExact(m.daily)}`} />
        <Fact
          label={t("자율 건당", "Autopay/tx")}
          value={m.auto_per_tx === "0" ? t("꺼짐", "Off") : `${fmtExact(m.auto_per_tx)} USDC`}
        />
        <Fact label={t("판매자", "Sellers")} value={m.sellers.length === 0 ? t("아무나", "Any") : t(`${m.sellers.length}곳`, `${m.sellers.length}`)} />
        <Fact
          label={t("기간", "Until")}
          value={expired ? t("끝남", "Ended") : m.expires_at === 0 ? t("끝 없음", "No end") : day(m.expires_at)}
          tone={expired ? "danger" : undefined}
        />
      </div>
      {m.stale && (
        <p role="alert" className="mt-3 text-sm leading-relaxed text-danger">
          {t(
            "다시 등록해 키가 바뀌었습니다. 이 AI 예산은 예전 키에 묶여 있어 이 AI의 결제를 모두 막고 있습니다. «수정»으로 다시 서명하십시오.",
            "The key changed when you re-registered. This AI budget is bound to the old key, so every payment from this AI is blocked — use Edit to re-sign it.",
          )}
        </p>
      )}
      {usage && usage.unresolved !== "0" && (
        <div className="mt-3">
          <UnresolvedNote id={id} amount={usage.unresolved} onChanged={onChanged} />
        </div>
      )}
      {expired && (
        <p role="alert" className="mt-3 text-sm leading-relaxed text-danger">
          {t("기간이 끝났습니다. 지금은 이 AI의 결제를 모두 막습니다.", "It has expired — every payment from this AI is blocked now.")}
        </p>
      )}
      {m.sellers.length > 0 && (
        <ul className="mt-4">
          {m.sellers.map((s) => (
            <li key={s} className="py-1 font-mono text-sm text-ink-500 break-all">{s}</li>
          ))}
        </ul>
      )}
      <p className="mt-4 text-sm text-ink-300">{t(`${day(m.issued_at)} 서명`, `Signed ${day(m.issued_at)}`)}</p>
      <div className="mt-4 flex items-center gap-2">
        <button type="button" onClick={onEdit} className={pill}>{t("수정", "Edit")}</button>
        <button type="button" onClick={onEnd} className={pill}>{t("종료", "End")}</button>
      </div>
    </>
  );
}
