// 거래 내역 팝오버(420px) 전용 컴팩트 뷰.

import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { AnimatePresence, motion } from "framer-motion";
import {
  AlertTriangle,
  ArrowDownLeft,
  ArrowUpRight,
  Ban,
  Check,
  Clock,
  Download,
  ExternalLink,
  FileSignature,
  History,
  Loader2,
  Undo2,
} from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtRelTime, shortenAddress } from "@/lib/format";
import {
  historyAmountText,
  historyCounterpartyAddress,
  historyEntryStatusInfo,
  historyTxHash,
  isConfirmedIncomingEntry,
  isIncomingHistoryEntry,
  isVaultAdminAction,
} from "@/lib/historyFormat";
import type { HistoryEntry } from "@/lib/types";
import { cardBase, enter } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { t } from "@/lib/i18n";
import { EntryMeta, SavingsLine } from "@/screens/history/HistoryExtras";
import { ExportPanel } from "@/screens/history/ExportPanel";

const POPOVER_ICON: Record<string, { icon: React.ReactNode; ring: string }> = {
  received: { icon: <ArrowDownLeft size={15} />, ring: "bg-ok-tint text-ok" },
  sent: { icon: <ArrowUpRight size={15} />, ring: "bg-ok-tint text-ok" },
  settled: { icon: <Check size={15} />, ring: "bg-ok-tint text-ok" },
  signed: { icon: <FileSignature size={15} />, ring: "bg-surface-hover text-ink-500" },
  blocked: { icon: <Ban size={15} />, ring: "bg-danger-tint text-danger" },
  failed: { icon: <AlertTriangle size={15} />, ring: "bg-danger-tint text-danger" },
  settle_failed: { icon: <AlertTriangle size={15} />, ring: "bg-danger-tint text-danger" },
  unknown: { icon: <AlertTriangle size={15} />, ring: "bg-danger-tint text-danger" },
  reverted: { icon: <Undo2 size={15} />, ring: "bg-surface-hover text-ink-500" },
  canceled: { icon: <Ban size={15} />, ring: "bg-surface-hover text-ink-500" },
  expired: { icon: <Clock size={15} />, ring: "bg-surface-hover text-ink-500" },
};

export function PopoverHistory({
  entries,
  error,
  onRetry,
  onMore,
  onClose,
}: {
  entries: HistoryEntry[] | null;
  error?: string | null;
  onRetry?: () => void;
  onMore?: () => void;
  onClose: () => void;
}) {
  const [exporting, setExporting] = useState(false);
  return (
    <SubPageShell
      icon={<History size={13} />}
      title={t("거래 내역", "History")}
      onClose={onClose}
      action={
        <button
          type="button"
          onClick={() => setExporting((v) => !v)}
          aria-expanded={exporting}
          className={cn(
            "inline-flex items-center gap-1.5 text-sm transition-colors",
            exporting ? "text-ok" : "text-ink-500 hover:text-ink-900",
          )}
        >
          <Download size={13} />
          {t("내보내기", "Export")}
        </button>
      }
    >
      <AnimatePresence initial={false}>{exporting && <ExportPanel key="export" />}</AnimatePresence>
      <SavingsLine />
      <motion.section {...enter} className={cn(cardBase, "px-4 py-3")}>
        {entries == null && error ? (
          <div className="flex flex-col items-center py-14 text-center">
            <div className="w-12 h-12 rounded-full flex items-center justify-center bg-danger-tint text-danger">
              <AlertTriangle size={20} />
            </div>
            <p className="mt-4 text-md font-medium text-ink-900">
              {t("거래 내역을 불러오지 못했습니다.", "Couldn't load transaction history.")}
            </p>
            <p className="mt-1.5 text-sm text-ink-500 break-all">{error}</p>
            {onRetry && (
              <button
                type="button"
                onClick={onRetry}
                className="mt-5 px-4 py-2 rounded-[var(--radius-pill)] bg-surface text-sm font-medium text-ink-900 hover:bg-surface-hover transition-colors"
              >
                {t("다시 시도", "Retry")}
              </button>
            )}
          </div>
        ) : entries == null ? (
          <div className="flex flex-col items-center py-14">
            <Loader2 size={22} className="animate-spin text-ok" />
            <p className="mt-3 text-md text-ink-500">{t("불러오는 중…", "Loading…")}</p>
          </div>
        ) : entries.length === 0 ? (
          <div className="flex flex-col items-center py-14 text-center">
            <p className="text-md text-ink-700">{t("아직 거래 내역이 없습니다.", "No transactions yet.")}</p>
            <p className="mt-1 text-sm text-ink-500">
              {t("받은 돈, 보낸 결제와 송금, 막힌 시도가 여기에 쌓입니다.", "Money you receive, payments and transfers you send, and blocked attempts show up here.")}
            </p>
          </div>
        ) : (
          <>
            <ul className="flex flex-col gap-1">
              {entries.map((e, i) => (
                <PopoverRow key={e.id ?? `${e.ts}-${i}`} entry={e} />
              ))}
            </ul>
            {onMore && !error && (
              <button
                type="button"
                onClick={onMore}
                className="mt-3 w-full py-3 rounded-[var(--radius-control)] text-sm font-medium text-ink-500 hover:text-ink-900 hover:bg-surface transition-colors"
              >
                {t("더 보기", "Show more")}
              </button>
            )}
          </>
        )}
      </motion.section>
    </SubPageShell>
  );
}

function PopoverRow({ entry }: { entry: HistoryEntry }) {
  const chain = useChain();
  const received = isIncomingHistoryEntry(entry);
  const confirmedIn = isConfirmedIncomingEntry(entry);
  const adminVault = isVaultAdminAction(entry);
  const visual = confirmedIn
    ? POPOVER_ICON.received
    : (POPOVER_ICON[entry.status] ?? POPOVER_ICON.failed);
  const info = historyEntryStatusInfo(entry);
  const linkTx = historyTxHash(entry);
  const showReason = (entry.status === "blocked" || entry.status === "failed") && Boolean(entry.detail);
  const addr = historyCounterpartyAddress(entry);
  const name = useAddressBook().nameOf(addr);
  const labelColor = info.tone === "bad" ? "text-danger" : "text-ink-500";

  return (
    <li className="flex items-center gap-3 px-2 py-3 rounded-[var(--radius-control)] hover:bg-surface-hover transition-colors">
      <div className={cn("shrink-0 w-9 h-9 rounded-full flex items-center justify-center", visual.ring)}>
        {visual.icon}
      </div>
      <div className="flex-1 min-w-0">
        <div className="flex items-baseline gap-1.5">
          {adminVault ? (
            <span className="text-md font-medium tracking-tight text-ink-900">{info.label}</span>
          ) : (
            <>
              <span className="num text-md font-medium tracking-tight text-ink-900">
                {confirmedIn ? "+" : ""}
                {historyAmountText(entry)}
              </span>
              <span className="text-sm text-ink-500">{entry.token}</span>
            </>
          )}
        </div>
        <p className={cn("mt-0.5 flex items-center gap-1 text-sm text-ink-500 truncate", !name && "font-mono")} title={addr || undefined}>
          {received ? <ArrowDownLeft size={11} className="shrink-0 text-ink-300" /> : <ArrowUpRight size={11} className="shrink-0 text-ink-300" />}
          {name ? <bdi className="truncate">{name}</bdi> : addr ? shortenAddress(addr) : t("컨트랙트에서", "From a contract")}
        </p>
        {showReason && <p className="mt-0.5 text-sm text-ink-500 truncate">{entry.detail}</p>}
        <EntryMeta entry={entry} />
      </div>
      <div className="shrink-0 flex flex-col items-end gap-0.5">
        <span className="text-sm text-ink-500 num">{fmtRelTime(entry.ts)}</span>
        {linkTx ? (
          <button
            type="button"
            onClick={() => openUrl(chain.explorerTx + linkTx).catch(() => {})}
            className={cn("inline-flex items-center gap-1 text-sm hover:text-ok transition-colors", labelColor)}
          >
            {info.label} <ExternalLink size={11} />
          </button>
        ) : (
          <span className={cn("text-sm", labelColor)}>{info.label}</span>
        )}
      </div>
    </li>
  );
}
