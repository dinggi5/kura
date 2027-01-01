// 거래 내역 금액 — 긴 금액은 숫자만 줄이고 기호는 늘 보인다. 등록 토큰은 기호가 겹칠 수 있어 계약 주소로 구분한다.

import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { historyAmountText, isConfirmedIncomingEntry } from "@/lib/historyFormat";
import { t } from "@/lib/i18n";
import type { HistoryEntry } from "@/lib/types";

export function HistoryAmount({ entry, className }: { entry: HistoryEntry; className?: string }) {
  const text = `${isConfirmedIncomingEntry(entry) ? "+" : ""}${historyAmountText(entry)}`;
  return (
    <span
      className={cn("num flex min-w-0 max-w-full items-baseline gap-1 text-md font-medium", className)}
      title={`${text} ${entry.token}`}
    >
      <span className="min-w-0 truncate">{text}</span>
      <span className="shrink-0 text-sm font-normal text-ink-500">{entry.token}</span>
    </span>
  );
}

/** 등록 토큰의 짧은 계약 주소. USDC·ETH는 그리지 않는다. 받는 주소와 붙어 나오는 곳에서는 `labeled`로 구분한다. */
export function TokenContract({
  entry,
  labeled,
  className,
}: {
  entry: HistoryEntry;
  labeled?: boolean;
  className?: string;
}) {
  if (!entry.token_address) return null;
  return (
    <span
      className={cn("block truncate text-sm text-ink-500", className)}
      title={`${t("토큰 계약", "Token contract")} ${entry.token_address}`}
    >
      {labeled && `${t("토큰 계약", "Token contract")} `}
      <span className="font-mono">{shortenAddress(entry.token_address)}</span>
    </span>
  );
}
