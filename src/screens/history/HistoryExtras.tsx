// 내역 화면 보조 조각 — 응답 캐시 절약 요약, 항목의 AI·프로젝트 꼬리표와 조달 영수증 해시.

import { Check, Copy } from "lucide-react";
import type { SavingsSummary } from "@/lib/agentTypes";
import { agentName } from "@/lib/agents";
import { fmtExact, parseBaseUnits } from "@/lib/format";
import type { HistoryEntry } from "@/lib/types";
import { useCopy } from "@/lib/useCopy";
import { usePoll } from "@/lib/usePoll";
import { t } from "@/lib/i18n";

export function SavingsLine() {
  const { data } = usePoll<SavingsSummary>("get_savings", 30_000);
  const total = parseBaseUnits(data?.total, 6);
  if (!data || total == null || total === 0n) return null;
  return (
    <p className="w-full px-4 py-3 rounded-[var(--radius-card)] bg-ok-tint text-sm text-ink-700 win:mb-6">
      {t("캐시로 아낀 금액", "Saved by cache")}
      <span className="ml-2 num font-medium text-ink-900">
        {t(`오늘 ${fmtExact(data.today)} · 7일 ${fmtExact(data.total)}`, `today ${fmtExact(data.today)} · 7 days ${fmtExact(data.total)}`)}
      </span>
      <span className="ml-1 text-ink-500">USDC</span>
    </p>
  );
}

const tag = "inline-block max-w-[10rem] truncate align-bottom px-1.5 rounded-[var(--radius-pill)] bg-surface text-sm text-ink-500";

function receiptHash(entry: HistoryEntry): string | null {
  if (!entry.receipt?.message) return null;
  try {
    const sha = (JSON.parse(entry.receipt.message) as { sha256?: unknown }).sha256;
    return typeof sha === "string" && /^[0-9a-f]{64}$/.test(sha) ? sha : null;
  } catch {
    return null;
  }
}

/** 서명한 AI·프로젝트 꼬리표와 영수증 해시. 셋 다 없으면 아무것도 그리지 않는다. */
export function EntryMeta({ entry }: { entry: HistoryEntry }) {
  const [copied, copy] = useCopy();
  const sha = receiptHash(entry);
  if (!entry.agent && !entry.project && !sha) return null;
  return (
    <div className="mt-1 flex flex-wrap items-center gap-1.5">
      {entry.agent && <span className={tag}>{agentName(entry.agent)}</span>}
      {entry.project && <span className={tag} title={entry.project}>{entry.project}</span>}
      {sha && (
        <button
          type="button"
          onClick={() => copy(sha)}
          title={t("SHA-256 복사", "Copy SHA-256")}
          className="inline-flex items-center gap-1 text-sm text-ink-500 hover:text-ok transition-colors"
        >
          {t("영수증", "Receipt")} · <span className="font-mono">{sha.slice(0, 12)}</span>
          {copied ? <Check size={11} /> : <Copy size={11} />}
        </button>
      )}
    </div>
  );
}
