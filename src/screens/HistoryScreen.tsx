// 거래 내역 화면. 넓은 창(768px 이상)에서는 절대 시각과 전체 주소를 표로 표시한다.

import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import {
  AlertTriangle,
  ArrowDownLeft,
  ArrowUpRight,
  Ban,
  Check,
  ExternalLink,
  FileSignature,
  History,
  Loader2,
  Clock,
  Undo2,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtAmount, fmtExact, fmtRelTime, shortenAddress } from "@/lib/format";
import type { HistoryEntry } from "@/lib/types";
import { cardBase, enter, shell } from "@/components/ui";
import { locale, t } from "@/lib/i18n";
import { useWide } from "@/lib/win";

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
  return (
    // 기록이 창보다 길어지면 justify-between 간격이 0이 되어 헤더가 카드에 붙는다.
    <main className={cn(shell, "gap-4")}>
      <header className="w-full max-w-md md:max-w-3xl flex items-center justify-between text-[12px] text-[var(--color-ink-500)]">
        <span className="flex items-center gap-2">
          <History size={12} className="text-[var(--color-accent)]" />
          {t("거래 내역", "History")}
        </span>
        <button
          type="button"
          onClick={onClose}
          className="hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors"
        >
          {t("닫기", "Close")}
        </button>
      </header>

      <motion.section {...enter} className={cn(cardBase, "max-w-md md:max-w-3xl px-5 py-4 md:px-6")}>
        {entries == null && error ? (
          <div className="flex flex-col items-center py-12 text-center">
            <div className="w-12 h-12 rounded-full flex items-center justify-center bg-amber-500/10 text-amber-600 dark:text-amber-500">
              <AlertTriangle size={20} />
            </div>
            <p className="mt-4 text-[13px] text-[var(--color-ink-700)] dark:text-[#E8E5DD]">
              {t("거래 내역을 불러오지 못했어요.", "Couldn't load transaction history.")}
            </p>
            <p className="mt-1 text-[11px] text-[var(--color-ink-300)] break-all">{error}</p>
            {onRetry && (
              <button
                type="button"
                onClick={onRetry}
                className="mt-4 px-3.5 py-1.5 rounded-[var(--radius-pill)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] text-[12px] text-[var(--color-ink-700)] dark:text-[#E8E5DD] hover:border-[var(--color-accent)] transition-colors"
              >
                {t("다시 시도", "Retry")}
              </button>
            )}
          </div>
        ) : entries == null ? (
          <div className="flex flex-col items-center py-12">
            <Loader2 size={22} className="animate-spin text-[var(--color-accent)]" />
            <p className="mt-3 text-[13px] text-[var(--color-ink-500)]">{t("불러오는 중…", "Loading…")}</p>
          </div>
        ) : entries.length === 0 ? (
          <div className="flex flex-col items-center py-12 text-center">
            <div className="w-12 h-12 rounded-full flex items-center justify-center bg-[var(--color-ivory-200)] dark:bg-[var(--color-night-700)] text-[var(--color-ink-300)]">
              <History size={20} />
            </div>
            <p className="mt-4 text-[13px] text-[var(--color-ink-500)]">
              {t("아직 거래 내역이 없어요.", "No transactions yet.")}
            </p>
            <p className="mt-1 text-[11px] text-[var(--color-ink-300)]">
              {t(
                "받은 돈과 보낸 송금, 차단된 시도가 여기에 쌓여요.",
                "Money you receive, payments you send, and blocked attempts show up here.",
              )}
            </p>
          </div>
        ) : (
          <>
            {wide ? (
              <HistoryTable entries={entries} />
            ) : (
              <ul className="divide-y divide-[var(--color-ivory-300)] dark:divide-[var(--color-night-700)]">
                {entries.map((e, i) => (
                  <HistoryRow key={`${e.ts}-${i}`} entry={e} />
                ))}
              </ul>
            )}
            {error && (
              <div className="mt-3 flex items-center justify-between gap-3 rounded-[var(--radius-card)] border border-amber-500/30 bg-amber-500/5 px-3.5 py-2.5 text-[11px] text-amber-700 dark:text-amber-400">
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
                className="mt-2 w-full py-3 text-[12px] text-[var(--color-ink-500)] hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors"
              >
                {t("더 보기", "Show more")}
              </button>
            )}
          </>
        )}
      </motion.section>

      <div />
    </main>
  );
}

const HISTORY_META: Record<string, { icon: React.ReactNode; ring: string; label: string; labelColor: string }> = {
  received: { icon: <ArrowDownLeft size={15} />, ring: "bg-[var(--color-accent)]/10 text-[var(--color-accent)]", label: t("받음", "Received"), labelColor: "" },
  sent: { icon: <ArrowUpRight size={15} />, ring: "bg-[var(--color-accent)]/10 text-[var(--color-accent)]", label: t("보냄", "Sent"), labelColor: "" },
  settled: { icon: <Check size={15} />, ring: "bg-[var(--color-accent)]/10 text-[var(--color-accent)]", label: t("정산됨", "Settled"), labelColor: "" },
  signed: { icon: <FileSignature size={15} />, ring: "bg-[var(--color-ink-500)]/10 text-[var(--color-ink-500)] dark:text-[#B5AFA2]", label: t("정산 대기", "Awaiting settlement"), labelColor: "text-[var(--color-ink-300)]" },
  blocked: { icon: <Ban size={15} />, ring: "bg-amber-500/10 text-amber-600 dark:text-amber-500", label: t("차단됨", "Blocked"), labelColor: "text-amber-600 dark:text-amber-500" },
  failed: { icon: <AlertTriangle size={15} />, ring: "bg-red-500/10 text-red-600 dark:text-red-500", label: t("실패", "Failed"), labelColor: "text-red-500/80" },
  settle_failed: { icon: <AlertTriangle size={15} />, ring: "bg-amber-500/10 text-amber-600 dark:text-amber-500", label: t("정산 미확인(실패 보고)", "Unconfirmed (reported failed)"), labelColor: "text-amber-600 dark:text-amber-500" },
  // 체인 수신 여부가 아직 확인되지 않은 송금이라 실패가 아닌 주의 색상으로 표시한다.
  unknown: { icon: <AlertTriangle size={15} />, ring: "bg-amber-500/10 text-amber-600 dark:text-amber-500", label: t("확인 필요", "Unconfirmed"), labelColor: "text-amber-600 dark:text-amber-500" },
  reverted: { icon: <Undo2 size={15} />, ring: "bg-[var(--color-ink-500)]/10 text-[var(--color-ink-500)] dark:text-[#B5AFA2]", label: t("되돌려짐", "Reverted"), labelColor: "text-[var(--color-ink-300)]" },
  expired: { icon: <Clock size={15} />, ring: "bg-[var(--color-ink-500)]/10 text-[var(--color-ink-500)] dark:text-[#B5AFA2]", label: t("만료 · 안 나감", "Expired · not paid"), labelColor: "text-[var(--color-ink-300)]" },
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
        "inline-flex items-center gap-1 text-[11px] hover:text-[var(--color-accent)] transition-colors",
        meta.labelColor || "text-[var(--color-ink-500)]",
      )}
    >
      {meta.label} <ExternalLink size={10} />
    </button>
  ) : (
    <span className={cn("text-[11px]", meta.labelColor || "text-[var(--color-ink-300)]")}>{meta.label}</span>
  );
}

function HistoryTable({ entries }: { entries: HistoryEntry[] }) {
  const th = "pb-2 text-left font-normal text-[11px] text-[var(--color-ink-300)]";
  return (
    <table className="w-full table-fixed">
      <colgroup>
        <col className="w-[9rem]" />
        <col />
        <col className="w-[8rem]" />
        <col className="w-[8rem]" />
      </colgroup>
      <thead>
        <tr>
          <th className={th}>{t("시각", "When")}</th>
          <th className={th}>{t("상대", "Counterparty")}</th>
          <th className={cn(th, "text-right pr-6")}>{t("금액", "Amount")}</th>
          <th className={th}>{t("상태", "Status")}</th>
        </tr>
      </thead>
      <tbody className="divide-y divide-[var(--color-ivory-300)] dark:divide-[var(--color-night-700)]">
        {entries.map((e, i) => (
          <HistoryTableRow key={`${e.ts}-${i}`} entry={e} />
        ))}
      </tbody>
    </table>
  );
}

function HistoryTableRow({ entry }: { entry: HistoryEntry }) {
  const { received, showReason } = rowFacts(entry);
  return (
    <tr className="align-top">
      <td className="py-3 text-[12px] text-[var(--color-ink-500)] num whitespace-nowrap">{fmtWhen(entry.ts)}</td>
      <td className="py-3 pr-4 min-w-0">
        <p className="flex items-center gap-1.5 text-[11px] text-[var(--color-ink-700)] dark:text-[#B5AFA2] font-mono truncate">
          <span className="shrink-0 text-[var(--color-ink-300)]">
            {received ? <ArrowDownLeft size={12} /> : <ArrowUpRight size={12} />}
          </span>
          <span className="truncate select-text">{entry.to || t("컨트랙트에서", "From a contract")}</span>
        </p>
        {showReason && <p className="mt-0.5 pl-[18px] text-[11px] text-[var(--color-ink-300)] truncate">{entry.detail}</p>}
      </td>
      <td className="py-3 pr-6 text-right whitespace-nowrap">
        <span className="num text-[14px] tracking-tight text-[var(--color-ink-900)] dark:text-[#E8E5DD]">
          {received ? "+" : ""}
          {amountText(entry)}
        </span>
        <span className="ml-1 text-[11px] text-[var(--color-ink-500)]">{entry.token}</span>
      </td>
      <td className="py-3">
        <StatusLabel entry={entry} />
      </td>
    </tr>
  );
}

function HistoryRow({ entry }: { entry: HistoryEntry }) {
  const { meta, received, showReason } = rowFacts(entry);

  return (
    <li className="flex items-center gap-3 py-3">
      <div className={cn("shrink-0 w-9 h-9 rounded-full flex items-center justify-center", meta.ring)}>
        {meta.icon}
      </div>

      <div className="flex-1 min-w-0">
        <div className="flex items-baseline gap-1.5">
          <span className="num text-[14px] tracking-tight text-[var(--color-ink-900)] dark:text-[#E8E5DD]">
            {amountText(entry)}
          </span>
          <span className="text-[11px] text-[var(--color-ink-500)]">{entry.token}</span>
        </div>
        <p className="mt-0.5 flex items-center gap-1 text-[11px] text-[var(--color-ink-300)] font-mono truncate">
          {received ? (
            <ArrowDownLeft size={10} className="shrink-0" />
          ) : (
            <ArrowUpRight size={10} className="shrink-0" />
          )}
          {entry.to ? shortenAddress(entry.to) : t("컨트랙트에서", "From a contract")}
        </p>
        {showReason && (
          <p className="mt-0.5 text-[11px] text-[var(--color-ink-300)] truncate">{entry.detail}</p>
        )}
      </div>

      <div className="shrink-0 flex flex-col items-end gap-1">
        <span className="text-[11px] text-[var(--color-ink-300)] num">{fmtRelTime(entry.ts)}</span>
        <StatusLabel entry={entry} />
      </div>
    </li>
  );
}
