// 큰 창 거래 내역의 보기(전체·금고·일반·프로젝트·판매자)와 기간 필터 순수 계산.

import { groupByProject, type HistoryScope, type ProjectGroup } from "@/lib/historyGroups";
import { isVaultEntry } from "@/lib/historyFormat";
import { sellersOf, type SellerSummary } from "@/lib/services";
import type { HistoryEntry } from "@/lib/types";

export type ViewScope = HistoryScope | `seller:${string}`;
export type HistoryPeriod = "all" | "30d" | "3m";

const DAY_SECONDS = 86_400;

/** 달력 기준 `months`개월 전 같은 시각. 그달에 없는 날짜는 말일로 맞춘다. */
function monthsBefore(now: Date, months: number): Date {
  const d = new Date(now.getTime());
  d.setDate(1);
  d.setMonth(d.getMonth() - months);
  const lastDay = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
  d.setDate(Math.min(now.getDate(), lastDay));
  return d;
}

/** 기간의 시작 시각(유닉스 초, 경계 포함). 전체 기간은 null 이다. */
export function periodStart(period: HistoryPeriod, now: Date): number | null {
  if (period === "30d") return Math.floor(now.getTime() / 1000) - 30 * DAY_SECONDS;
  if (period === "3m") return Math.floor(monthsBefore(now, 3).getTime() / 1000);
  return null;
}

export type HistoryView = {
  /** 기간과 무관하게 불러온 기록이 하나라도 있는지. */
  hasEntries: boolean;
  hasNoProject: boolean;
  /** 불러온 기록이 고른 기간을 모두 덮어 더 불러와도 결과가 같은지. */
  coversPeriod: boolean;
  all: HistoryEntry[];
  vault: HistoryEntry[];
  general: HistoryEntry[];
  noProject: HistoryEntry[];
  projects: ProjectGroup[];
  sellers: SellerSummary[];
  paidAllUsdc: bigint;
  paidNoProjectUsdc: bigint;
};

/**
 * 건수·합계·행을 모두 같은 기간으로 집계한다.
 * 프로젝트·판매자 목록은 전체 기록에서 뽑아, 기간만 바꿨을 때 보던 항목이 사라지지 않게 한다.
 */
export function buildHistoryView(entries: HistoryEntry[], start: number | null): HistoryView {
  const rows = start === null ? entries : entries.filter((e) => e.ts >= start);
  const full = groupByProject(entries);
  const grouped = start === null ? full : groupByProject(rows);
  const byProject = new Map(grouped.projects.map((g) => [g.project, g]));
  const fullSellers = sellersOf(entries);
  const bySeller = new Map((start === null ? fullSellers : sellersOf(rows)).map((s) => [s.key, s]));
  const all = [...rows].sort((a, b) => b.ts - a.ts);

  return {
    hasEntries: entries.length > 0,
    hasNoProject: full.noProject.length > 0,
    // 시작 시각과 같은 행은 아직 안 불러온 쪽에도 있을 수 있어 그보다 앞선 행이 있어야 한다.
    coversPeriod: start !== null && entries.some((e) => e.ts < start),
    all,
    vault: all.filter(isVaultEntry),
    general: all.filter((e) => !isVaultEntry(e)),
    noProject: grouped.noProject,
    projects: full.projects.map(
      (g) => byProject.get(g.project) ?? { ...g, rows: [], paidUsdc: 0n, paidEth: 0n },
    ),
    sellers: fullSellers.map((s) => {
      const inPeriod = bySeller.get(s.key);
      // 수취 주소는 전체 기록 기준을 유지해야 «여러 수취 주소» 경고가 기간에 따라 사라지지 않는다.
      return {
        ...s,
        count: inPeriod?.count ?? 0,
        paidUsdc: inPeriod?.paidUsdc ?? 0n,
        paidEth: inPeriod?.paidEth ?? 0n,
        hasOtherToken: inPeriod?.hasOtherToken ?? false,
        entries: start === null ? s.entries : s.entries.filter((e) => e.ts >= start),
      };
    }),
    paidAllUsdc: grouped.paidAllUsdc,
    paidNoProjectUsdc: grouped.paidNoProjectUsdc,
  };
}

/** 보기 항목에 해당하는 행(최신순). */
export function rowsInScope(view: HistoryView, scope: ViewScope): HistoryEntry[] {
  if (scope === "all") return view.all;
  if (scope === "vault") return view.vault;
  if (scope === "general") return view.general;
  if (scope === "nojob") return view.noProject;
  if (scope.startsWith("project:")) return view.projects.find((g) => g.project === scope.slice(8))?.rows ?? [];
  return view.sellers.find((s) => s.key === scope.slice(7))?.entries ?? [];
}

/** 고른 보기가 불러온 기록에서 사라졌는지 판정한다. 기간 때문에 비었을 뿐이면 사라진 것이 아니다. */
export function isScopeLost(view: HistoryView, scope: ViewScope, openProject: string | null): boolean {
  if (scope === "all") return false;
  if (scope === "vault" || scope === "general") return !view.hasEntries;
  if (scope === "nojob") return !view.hasNoProject || (openProject === null && view.projects.length === 0);
  if (scope.startsWith("project:")) {
    const name = scope.slice(8);
    return name !== openProject && !view.projects.some((g) => g.project === name);
  }
  return !view.sellers.some((s) => s.key === scope.slice(7));
}

/** 내보내기는 자체 기간·프로젝트만 고를 수 있어, 그 밖의 조건을 건 보기에서는 쓰지 않는다. */
export function canExportScope(scope: ViewScope, period: HistoryPeriod): boolean {
  return period === "all" && (scope === "all" || scope.startsWith("project:"));
}
