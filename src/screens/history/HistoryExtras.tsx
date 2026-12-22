// 내역 화면 보조 조각 — 응답 캐시 절약 요약, 항목의 AI·프로젝트 꼬리표·조달 영수증 해시·검증 링크 복사.

import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, Link2 } from "lucide-react";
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

function settledTx(entry: HistoryEntry): string | null {
  const raw =
    entry.status === "settled"
      ? entry.settle_tx ?? ""
      : entry.status === "sent" || entry.status === "received"
        ? entry.detail
        : "";
  const tx = raw.trim();
  return /^0x[0-9a-fA-F]{64}$/.test(tx) ? tx : null;
}

/** 서명한 AI·프로젝트 꼬리표, 영수증 해시 및 검증 링크 복사. 표시할 내용이 없으면 그리지 않는다. */
export function EntryMeta({ entry }: { entry: HistoryEntry }) {
  const [copiedSha, copySha] = useCopy();
  const [copiedLink, copyLink] = useCopy();
  const sha = receiptHash(entry);
  const tx = settledTx(entry);
  const showVerify = Boolean(tx && (entry.agent || entry.project || sha || entry.mandate));
  if (!entry.agent && !entry.project && !sha && !showVerify) return null;

  async function onCopyVerify() {
    if (!tx) return;
    try {
      const url = await invoke<string>("get_verify_link", { tx, entryId: entry.id ?? null });
      await copyLink(url);
    } catch {
      // 링크 생성 실패 시 복사됨 표시를 띄우지 않는다.
    }
  }

  return (
    <div className="mt-1 flex flex-wrap items-center gap-1.5">
      {entry.agent && <span className={tag}>{agentName(entry.agent)}</span>}
      {entry.project && <span className={tag} title={entry.project}>{entry.project}</span>}
      {sha && (
        <button
          type="button"
          onClick={() => copySha(sha)}
          title={t("SHA-256 복사", "Copy SHA-256")}
          className="inline-flex items-center gap-1 text-sm text-ink-500 hover:text-ok transition-colors"
        >
          {t("영수증", "Receipt")} · <span className="font-mono">{sha.slice(0, 12)}</span>
          {copiedSha ? <Check size={11} /> : <Copy size={11} />}
        </button>
      )}
      {showVerify && (
        <button
          type="button"
          onClick={onCopyVerify}
          title={t("무서버 검증 링크 복사", "Copy verification link")}
          className="inline-flex items-center gap-1 text-sm text-ink-500 hover:text-ok transition-colors"
        >
          {copiedLink ? <Check size={11} /> : <Link2 size={11} />}
          {copiedLink ? t("링크 복사됨", "Link copied") : t("검증 링크", "Verify link")}
        </button>
      )}
    </div>
  );
}
