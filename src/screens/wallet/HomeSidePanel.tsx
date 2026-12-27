// 큰 창 홈 우측 38.2% 상시 보조 패널 — 상단 명령 바·워커 확장 슬롯 + 하단 최근 거래 영역.

import type { ReactNode } from "react";
import type { HistoryEntry } from "@/lib/types";
import { RecentActivityBlock } from "./RecentActivityBlock";

export interface HomeSidePanelProps {
  /** 상단 명령 바·워커 영역 확장 슬롯. */
  topSlot?: ReactNode;
  entries: HistoryEntry[] | null;
  historyError: string | null;
  onRetryHistory: () => void;
  onOpenHistory: () => void;
  sending: boolean;
}

export function HomeSidePanel({
  topSlot,
  entries,
  historyError,
  onRetryHistory,
  onOpenHistory,
  sending,
}: HomeSidePanelProps) {
  return (
    <div className="min-w-0 flex flex-col gap-8">
      {topSlot}
      <RecentActivityBlock
        entries={entries}
        error={historyError}
        onRetry={onRetryHistory}
        onViewAll={onOpenHistory}
        disabled={sending}
      />
    </div>
  );
}
