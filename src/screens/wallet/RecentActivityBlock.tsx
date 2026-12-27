// 큰 창 홈 우측 보조 패널의 최근 거래 5건 간편 보기 + «전체 보기»(거래 내역 탭 이동).

import { useEffect, useMemo, useState } from "react";
import { ArrowDownLeft, ArrowUpRight, ChevronRight } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { fmtRelTime, shortenAddress } from "@/lib/format";
import {
  fmtHistoryWhen,
  historyAmountText,
  historyOriginHost,
  historyStatusInfo,
} from "@/lib/historyFormat";
import { historyEntryKey } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import type { HistoryEntry } from "@/lib/types";
import { Empty, Eyebrow, Loading } from "@/components/win";

const RECENT_LIMIT = 5;

export function RecentActivityBlock({
  entries,
  error,
  onRetry,
  onViewAll,
  disabled = false,
}: {
  entries: HistoryEntry[] | null;
  error: string | null;
  onRetry: () => void;
  onViewAll: () => void;
  disabled?: boolean;
}) {
  const { nameOf } = useAddressBook();
  const [, setRelTick] = useState(0);

  const recent = useMemo(() => {
    if (entries === null) return null;
    return [...entries].sort((a, b) => b.ts - a.ts).slice(0, RECENT_LIMIT);
  }, [entries]);

  const hasRows = Boolean(recent && recent.length > 0);
  // 창이 오래 열려 있어도 상대 시각(방금 · N분 전)이 굳지 않도록 1분마다 갱신한다.
  useEffect(() => {
    if (!hasRows) return;
    const id = setInterval(() => {
      if (!document.hidden) setRelTick((n) => n + 1);
    }, 60_000);
    return () => clearInterval(id);
  }, [hasRows]);

  return (
    <section aria-label={t("최근 거래", "Recent activity")} className="min-w-0">
      <div className="flex items-center justify-between gap-2 min-w-0">
        <Eyebrow>{t("최근 거래", "Recent activity")}</Eyebrow>
        <button
          type="button"
          onClick={onViewAll}
          disabled={disabled}
          className={cn(
            "shrink-0 inline-flex items-center gap-0.5 text-sm font-medium text-ink-500",
            "hover:text-ink-900 transition-colors duration-[var(--duration-fast)]",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40 rounded-md",
            "disabled:opacity-40 disabled:pointer-events-none",
          )}
        >
          <span>{t("전체 보기", "View all")}</span>
          <ChevronRight size={13} aria-hidden />
        </button>
      </div>

      <div className="mt-4">
        {recent === null && error ? (
          <div className="space-y-2 py-1">
            <p className="text-md text-ink-700">
              {t("거래 내역을 불러오지 못했습니다.", "Couldn't load transaction history.")}
            </p>
            <p className="text-sm text-danger break-words">{error}</p>
            <button
              type="button"
              onClick={onRetry}
              className="text-sm font-medium text-ink-700 hover:text-ink-900 underline underline-offset-2 transition-colors"
            >
              {t("다시 시도", "Retry")}
            </button>
          </div>
        ) : recent === null ? (
          <Loading />
        ) : recent.length === 0 ? (
          <Empty title={t("아직 거래 내역이 없습니다.", "No transactions yet.")} />
        ) : (
          <>
            <ul className="flex flex-col gap-1 -mx-3">
              {recent.map((entry, idx) => {
                const key = historyEntryKey(entry, idx);
                const info = historyStatusInfo(entry.status);
                const received = entry.status === "received";
                const originHost = historyOriginHost(entry.origin);
                const named = nameOf(entry.to);
                const counterparty =
                  originHost ||
                  named ||
                  (entry.to ? shortenAddress(entry.to) : t("컨트랙트에서", "From a contract"));
                const isMonoAddr = !originHost && !named && Boolean(entry.to);
                const dt = new Date(entry.ts * 1000);
                const isoTime = Number.isNaN(dt.getTime()) ? undefined : dt.toISOString();

                return (
                  <li key={key}>
                    <button
                      type="button"
                      onClick={onViewAll}
                      disabled={disabled}
                      className={cn(
                        "w-full text-left rounded-[var(--radius-control)] px-3 py-2.5",
                        "hover:bg-surface-hover transition-colors duration-[var(--duration-fast)]",
                        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40",
                        "disabled:opacity-45 disabled:pointer-events-none",
                      )}
                    >
                      <div className="flex items-baseline justify-between gap-3 min-w-0">
                        <span className="min-w-0 flex-1 flex items-center gap-1.5">
                          <span className="shrink-0 text-ink-300" aria-hidden>
                            {received ? <ArrowDownLeft size={14} /> : <ArrowUpRight size={14} />}
                          </span>
                          <span
                            className={cn(
                              "truncate text-md font-medium text-ink-900",
                              isMonoAddr && "font-mono text-sm font-normal text-ink-700",
                            )}
                            title={entry.origin || entry.to || undefined}
                          >
                            {counterparty}
                          </span>
                        </span>
                        <span
                          className={cn(
                            "num shrink-0 max-w-[55%] truncate text-md font-medium",
                            info.struck
                              ? "line-through text-ink-300"
                              : info.tone === "bad"
                                ? "text-danger"
                                : "text-ink-900",
                          )}
                        >
                          {received ? "+" : ""}
                          {historyAmountText(entry)}{" "}
                          <span className="text-sm font-normal text-ink-500">{entry.token}</span>
                        </span>
                      </div>
                      <div className="mt-1 flex items-center justify-between gap-3 min-w-0 pl-5">
                        <time
                          dateTime={isoTime}
                          title={fmtHistoryWhen(entry.ts)}
                          className="num shrink-0 text-sm text-ink-500"
                        >
                          {fmtRelTime(entry.ts)}
                        </time>
                        <span
                          className={cn(
                            "min-w-0 truncate text-sm",
                            info.tone === "bad" ? "text-danger font-medium" : "text-ink-500",
                          )}
                        >
                          {info.label}
                        </span>
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
            {error && (
              <div
                role="alert"
                className="mt-4 flex items-center justify-between gap-3 rounded-[var(--radius-control)] bg-danger-tint px-3.5 py-2.5 text-sm text-danger"
              >
                <span className="min-w-0 truncate">{error}</span>
                <button
                  type="button"
                  onClick={onRetry}
                  className="shrink-0 font-medium underline underline-offset-2"
                >
                  {t("다시 시도", "Retry")}
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </section>
  );
}
