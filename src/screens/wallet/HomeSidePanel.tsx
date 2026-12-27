// 큰 창 홈 우측 38.2% 상시 보조 패널 — 상단 명령 바·워커 확장 슬롯 + 하단 최근 거래 영역.

import type { ReactNode } from "react";
import type { HistoryEntry } from "@/lib/types";
import { RecentActivityBlock } from "./RecentActivityBlock";

export interface HomeSidePanelProps {
  /** 상단 경량 명령 바 확장 슬롯(후속 기능 주입용). */
  commandSlot?: ReactNode;
  /** 상단 자동화 워커 현황 확장 슬롯(후속 기능 주입용). */
  workerSlot?: ReactNode;
  entries: HistoryEntry[] | null;
  historyError: string | null;
  onRetryHistory: () => void;
  onOpenHistory: () => void;
  sending: boolean;
}

export function HomeSidePanel({
  commandSlot,
  workerSlot,
  entries,
  historyError,
  onRetryHistory,
  onOpenHistory,
  sending,
}: HomeSidePanelProps) {
  const hasTopSlot = Boolean(commandSlot || workerSlot);

  return (
    <div className="min-w-0 flex flex-col gap-8">
      {hasTopSlot && (
        <div className="min-w-0 flex flex-col gap-6">
          {commandSlot}
          {workerSlot}
        </div>
      )}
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
