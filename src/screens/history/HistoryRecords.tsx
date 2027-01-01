// 큰 창 거래 내역 본문 — 불러오기·오류·빈 상태·목록과 더 오래된 기록 보기.

import { t } from "@/lib/i18n";
import type { HistoryEntry } from "@/lib/types";
import { Empty, GhostButton, Loading } from "@/components/win";
import { HistoryList } from "@/screens/history/HistoryList";

export function NoMatch() {
  return <Empty title={t("이 조건에 맞는 거래가 없습니다.", "No transactions match this view.")} />;
}

export function HistoryErrorBar({ error, onRetry }: { error: string; onRetry?: () => void }) {
  return (
    <div className="mt-5 flex items-center justify-between gap-3 rounded-[var(--radius-control)] bg-danger-tint px-4 py-3 text-sm text-danger">
      <span className="min-w-0 truncate">{error}</span>
      {onRetry && (
        <button type="button" onClick={onRetry} className="shrink-0 font-medium underline underline-offset-2">
          {t("다시 시도", "Retry")}
        </button>
      )}
    </div>
  );
}

export function HistoryRecords({
  rows,
  hasEntries,
  error,
  onRetry,
  onMore,
}: {
  /** 현재 보기·기간의 행. 아직 불러오지 못했으면 null 이다. */
  rows: HistoryEntry[] | null;
  hasEntries: boolean;
  error?: string | null;
  onRetry?: () => void;
  onMore?: () => void;
}) {
  if (rows === null) {
    if (!error) return <Loading />;
    return (
      <div className="space-y-3 py-6">
        <p className="text-md font-medium text-ink-900">
          {t("거래 내역을 불러오지 못했습니다.", "Couldn't load transaction history.")}
        </p>
        <p className="text-sm text-danger break-words">{error}</p>
        {onRetry && <GhostButton onClick={onRetry}>{t("다시 시도", "Retry")}</GhostButton>}
      </div>
    );
  }

  return (
    <>
      {rows.length > 0 ? (
        <HistoryList entries={rows} />
      ) : hasEntries ? (
        <NoMatch />
      ) : (
        <Empty
          title={t("아직 거래 내역이 없습니다.", "No transactions yet.")}
          body={t(
            "받은 돈, 보낸 결제와 송금, 막힌 시도가 여기에 쌓입니다.",
            "Money you receive, payments and transfers you send, and blocked attempts show up here.",
          )}
        />
      )}
      {error && <HistoryErrorBar error={error} onRetry={onRetry} />}
      {onMore && !error && (
        <button
          type="button"
          onClick={onMore}
          className="mt-5 text-sm font-medium text-ink-500 hover:text-ink-900 underline underline-offset-2 transition-colors"
        >
          {t("더 오래된 기록 보기", "Load older transactions")}
        </button>
      )}
    </>
  );
}
