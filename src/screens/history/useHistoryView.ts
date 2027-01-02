// 큰 창 거래 내역의 보기·기간 선택 상태와 집계 결과.

import { useEffect, useMemo, useState } from "react";
import type { HistoryEntry } from "@/lib/types";
import {
  buildHistoryView,
  isScopeLost,
  periodStart,
  type HistoryPeriod,
  type ViewScope,
} from "@/screens/history/historyFilter";

/** 창을 오래 열어 두거나 잠자기에서 깨어나도 기간 기준 시각이 낡지 않게 주기적으로 갱신한다. */
function useMinuteTick(on: boolean): number {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!on) return;
    const bump = () => setTick((n) => n + 1);
    const onVisible = () => {
      if (!document.hidden) bump();
    };
    const id = setInterval(bump, 60_000);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      clearInterval(id);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [on]);
  return tick;
}

export function useHistoryView(entries: HistoryEntry[] | null, openProject: string | null) {
  const [scope, setScope] = useState<ViewScope>("all");
  const [picked, setPeriod] = useState<HistoryPeriod>("all");
  const empty = entries !== null && entries.length === 0;
  // 기록이 없으면 기간 선택이 보이지 않으므로 숨은 조건이 남지 않게 한다.
  const period: HistoryPeriod = !empty && entries !== null ? picked : "all";
  const tick = useMinuteTick(period !== "all");

  const start = useMemo(() => periodStart(period, new Date()), [period, entries, tick]);
  const view = useMemo(() => buildHistoryView(entries ?? [], start), [entries, start]);

  const lost = entries !== null && isScopeLost(view, scope, openProject);
  useEffect(() => {
    if (empty && picked !== "all") setPeriod("all");
  }, [empty, picked]);
  useEffect(() => {
    if (lost) setScope("all");
  }, [lost]);

  return { scope, setScope, period, setPeriod, view };
}
