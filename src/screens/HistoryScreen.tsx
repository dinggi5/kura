// 거래 내역 화면 — 구분선 없는 여백 위계. 넓은 창(768px 이상)에서는 절대 시각과 전체 주소를 표로 표시한다.

import { openUrl } from "@tauri-apps/plugin-opener";
import { AnimatePresence, motion } from "framer-motion";
import { useState } from "react";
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
import { fmtAmount, fmtExact, fmtRelTime, shortenAddress } from "@/lib/format";
import type { HistoryEntry } from "@/lib/types";
import { cardBase, enter } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { locale, t } from "@/lib/i18n";
import { isWindow, useWide } from "@/lib/win";
import { EntryMeta, SavingsLine } from "@/screens/history/HistoryExtras";
import { ExportPanel } from "@/screens/history/ExportPanel";

export function HistoryScreen({
  entries,
  error,
  onRetry,
  onMore,
  onClose,
}: {
  entries: HistoryEntry[] | null;
  error?: string | null;
  onRetry?: () => void;
  /** 더 오래된 기록이 남아 있을 때만 전달된다. */
  onMore?: () => void;
  onClose: () => void;
}) {
  const wide = useWide();
  const [exporting, setExporting] = useState(false);

  return (
    <SubPageShell
      icon={<History size={isWindow ? 18 : 13} />}
      title={t("거래 내역", "History")}
      onClose={isWindow ? undefined : onClose}
      wide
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
      <motion.section
        {...enter}
        className={cn(!isWindow && cn(cardBase, "px-4 py-3"))}
      >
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
            <div className="w-12 h-12 rounded-full flex items-center justify-center bg-surface text-ink-300">
              <History size={20} />
            </div>
            <p className="mt-4 text-md text-ink-700">
              {t("아직 거래 내역이 없습니다.", "No transactions yet.")}
            </p>
            <p className="mt-1 text-sm text-ink-500">
              {t(
                "받은 돈, 보낸 결제와 송금, 막힌 시도가 여기에 쌓입니다.",
                "Money you receive, payments and transfers you send, and blocked attempts show up here.",
              )}
            </p>
          </div>
        ) : (
          <>
            {wide ? (
              <HistoryTable entries={entries} />
            ) : (
              <ul className="flex flex-col gap-1">
                {entries.map((e, i) => (
                  <HistoryRow key={`${e.ts}-${i}`} entry={e} />
                ))}
              </ul>
            )}
            {error && (
              <div className="mt-4 flex items-center justify-between gap-3 rounded-[var(--radius-control)] bg-danger-tint px-4 py-3 text-sm text-danger">
                <span className="min-w-0 truncate">{error}</span>
                {onRetry && (
                  <button
                    type="button"
                    onClick={onRetry}
                    className="shrink-0 font-medium underline underline-offset-2 hover:opacity-80 transition-opacity"
                  >
                    {t("다시 시도", "Retry")}
                  </button>
                )}
              </div>
            )}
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

const HISTORY_META: Record<
  string,
  { icon: React.ReactNode; ring: string; label: string; labelColor: string }
> = {
  received: {
    icon: <ArrowDownLeft size={15} />,
    ring: "bg-ok-tint text-ok",
    label: t("받음", "Received"),
    labelColor: "",
  },
  sent: {
    icon: <ArrowUpRight size={15} />,
    ring: "bg-ok-tint text-ok",
    label: t("보냄", "Sent"),
    labelColor: "",
  },
  settled: {
    icon: <Check size={15} />,
    ring: "bg-ok-tint text-ok",
    label: t("정산됨", "Settled"),
    labelColor: "",
  },
  signed: {
    icon: <FileSignature size={15} />,
    ring: "bg-surface-hover text-ink-500",
    label: t("정산 대기", "Awaiting settlement"),
    labelColor: "text-ink-500",
  },
  blocked: {
    icon: <Ban size={15} />,
    ring: "bg-danger-tint text-danger",
    label: t("차단됨", "Blocked"),
    labelColor: "text-danger",
  },
  failed: {
    icon: <AlertTriangle size={15} />,
    ring: "bg-danger-tint text-danger",
    label: t("실패", "Failed"),
    labelColor: "text-danger",
  },
  settle_failed: {
    icon: <AlertTriangle size={15} />,
    ring: "bg-danger-tint text-danger",
    label: t("정산 미확인(실패 보고)", "Unconfirmed (reported failed)"),
    labelColor: "text-danger",
  },
  unknown: {
    icon: <AlertTriangle size={15} />,
    ring: "bg-danger-tint text-danger",
    label: t("확인 필요", "Unconfirmed"),
    labelColor: "text-danger",
  },
  reverted: {
    icon: <Undo2 size={15} />,
    ring: "bg-surface-hover text-ink-500",
    label: t("되돌려짐", "Reverted"),
    labelColor: "text-ink-500",
  },
  canceled: {
    icon: <Ban size={15} />,
    ring: "bg-surface-hover text-ink-500",
    label: t("결제 취소 · 나가지 않음", "Canceled · not paid"),
    labelColor: "text-ink-500",
  },
  expired: {
    icon: <Clock size={15} />,
    ring: "bg-surface-hover text-ink-500",
    label: t("만료 · 나가지 않음", "Expired · not paid"),
    labelColor: "text-ink-500",
  },
};

/** USDC는 소액 x402 금액이 반올림으로 왜곡되지 않게 그대로 표시한다. */
function amountText(entry: HistoryEntry): string {
  if (entry.token !== "ETH") return fmtExact(entry.amount);
  const short = fmtAmount(entry.amount, 5);
  return short === "0" && Number(entry.amount) > 0 ? entry.amount : short;
}

/** 목록과 표가 동일한 링크·사유 표시 규칙을 공유한다. */
function rowFacts(entry: HistoryEntry) {
  const meta = HISTORY_META[entry.status] ?? HISTORY_META.failed;

  // 탐색기 링크용 tx 해시 추출(컨트랙트 내부 ETH 입금은 해시가 없어 빈 문자열).
  const received = entry.status === "received";
  const linkTx =
    entry.status === "sent" || entry.status === "unknown" || entry.status === "reverted" || received
      ? entry.detail
      : entry.status === "settled"
        ? entry.settle_tx ?? ""
        : "";
  const hasLink = /^0x[0-9a-fA-F]{64}$/.test(linkTx.trim());
  // signed/settled의 detail은 nonce이므로 차단·실패 사유만 표시한다.
  const showReason = (entry.status === "blocked" || entry.status === "failed") && !!entry.detail;
  return { meta, received, linkTx, hasLink, showReason };
}

function fmtWhen(ts: number): string {
  const d = new Date(ts * 1000);
  const thisYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleString(locale(), {
    ...(thisYear ? {} : { year: "numeric" }),
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function StatusLabel({ entry }: { entry: HistoryEntry }) {
  const chain = useChain();
  const { meta, linkTx, hasLink } = rowFacts(entry);
  return hasLink ? (
    <button
      type="button"
      onClick={() => openUrl(chain.explorerTx + linkTx).catch(() => {})}
      aria-label={`${meta.label} — ${t("탐색기에서 보기", "View in explorer")}`}
      className={cn(
        "inline-flex items-center gap-1 text-sm hover:text-ok transition-colors",
        meta.labelColor || "text-ink-500",
      )}
    >
      {meta.label} <ExternalLink size={11} />
    </button>
  ) : (
    <span className={cn("text-sm", meta.labelColor || "text-ink-500")}>{meta.label}</span>
  );
}

function HistoryTable({ entries }: { entries: HistoryEntry[] }) {
  const th = "pb-3 text-left font-normal text-sm text-ink-500";
  return (
    <table className="w-full table-fixed border-collapse">
      <colgroup>
        <col className="w-[9.5rem]" />
        <col />
        <col className="w-[8.5rem]" />
        <col className="w-[9rem]" />
      </colgroup>
      <thead>
        <tr>
          <th className={cn(th, "pl-3")}>{t("시각", "When")}</th>
          <th className={th}>{t("상대", "Counterparty")}</th>
          <th className={cn(th, "text-right pr-6")}>{t("금액", "Amount")}</th>
          <th className={cn(th, "pr-3")}>{t("상태", "Status")}</th>
        </tr>
      </thead>
      <tbody>
        {entries.map((e, i) => (
          <HistoryTableRow key={`${e.ts}-${i}`} entry={e} />
        ))}
      </tbody>
    </table>
  );
}

function HistoryTableRow({ entry }: { entry: HistoryEntry }) {
  const { received, showReason } = rowFacts(entry);
  const name = useAddressBook().nameOf(entry.to);
  return (
    <tr className="align-top hover:bg-surface transition-colors">
      <td className="py-3.5 pl-3 rounded-l-[var(--radius-control)] text-sm text-ink-500 num whitespace-nowrap">
        {fmtWhen(entry.ts)}
      </td>
      <td className="py-3.5 pr-4 min-w-0">
        <p className={cn("flex items-center gap-1.5 text-sm text-ink-700 truncate", !name && "font-mono")}>
          <span className="shrink-0 text-ink-300">
            {received ? <ArrowDownLeft size={13} /> : <ArrowUpRight size={13} />}
          </span>
          <span className="truncate select-text" title={entry.to || undefined}>
            {name ? <bdi>{name}</bdi> : entry.to || t("컨트랙트에서", "From a contract")}
          </span>
        </p>
        {showReason && <p className="mt-0.5 pl-[19px] text-sm text-ink-500 truncate">{entry.detail}</p>}
        <div className="pl-[19px]"><EntryMeta entry={entry} /></div>
      </td>
      <td className="py-3.5 pr-6 text-right whitespace-nowrap">
        <span className="num text-md font-medium tracking-tight text-ink-900">
          {received ? "+" : ""}
          {amountText(entry)}
        </span>
        <span className="ml-1 text-sm text-ink-500">{entry.token}</span>
      </td>
      <td className="py-3.5 pr-3 rounded-r-[var(--radius-control)]">
        <StatusLabel entry={entry} />
      </td>
    </tr>
  );
}

function HistoryRow({ entry }: { entry: HistoryEntry }) {
  const { meta, received, showReason } = rowFacts(entry);
  const name = useAddressBook().nameOf(entry.to);

  return (
    <li className="flex items-center gap-3 px-2 py-3 rounded-[var(--radius-control)] hover:bg-surface-hover win:hover:bg-surface transition-colors">
      <div className={cn("shrink-0 w-9 h-9 rounded-full flex items-center justify-center", meta.ring)}>
        {meta.icon}
      </div>

      <div className="flex-1 min-w-0">
        <div className="flex items-baseline gap-1.5">
          <span className="num text-md font-medium tracking-tight text-ink-900">
            {amountText(entry)}
          </span>
          <span className="text-sm text-ink-500">{entry.token}</span>
        </div>
        <p className={cn("mt-0.5 flex items-center gap-1 text-sm text-ink-500 truncate", !name && "font-mono")}
          title={entry.to || undefined}>
          {received ? (
            <ArrowDownLeft size={11} className="shrink-0 text-ink-300" />
          ) : (
            <ArrowUpRight size={11} className="shrink-0 text-ink-300" />
          )}
          {name ? <bdi className="truncate">{name}</bdi> : entry.to ? shortenAddress(entry.to) : t("컨트랙트에서", "From a contract")}
        </p>
        {showReason && <p className="mt-0.5 text-sm text-ink-500 truncate">{entry.detail}</p>}
        <EntryMeta entry={entry} />
      </div>

      <div className="shrink-0 flex flex-col items-end gap-0.5">
        <span className="text-sm text-ink-500 num">{fmtRelTime(entry.ts)}</span>
        <StatusLabel entry={entry} />
      </div>
    </li>
  );
}
