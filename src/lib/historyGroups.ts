// 거래 내역 프로젝트별 집계 및 홈 게이지용 정밀 십진(BigInt) 계산 유틸리티.

import { fmtExact, formatBaseUnits, parseBaseUnits } from "./format";
import { locale } from "./i18n";
import type { HistoryEntry } from "./types";

export type HistoryScope = "all" | "vault" | "general" | "nojob" | `project:${string}`;

export type ProjectGroup = {
  project: string;
  rows: HistoryEntry[];
  paidUsdc: bigint;
  paidEth: bigint;
  last: number;
};

const PAID_STATUSES = new Set(["sent", "settled"]);

/** 거래 내역을 프로젝트별로 묶고 최근 활동 순으로 정렬한다. */
export function groupByProject(entries: HistoryEntry[]): {
  projects: ProjectGroup[];
  noProject: HistoryEntry[];
  paidAllUsdc: bigint;
  paidNoProjectUsdc: bigint;
} {
  const map = new Map<string, ProjectGroup>();
  const noProject: HistoryEntry[] = [];
  let paidAllUsdc = 0n;
  let paidNoProjectUsdc = 0n;

  for (const e of entries) {
    // 금고 자금 이동·관리는 한도(`spend.json`) 대상 AI 결제·외부 송금이 아니므로 결제 합계에서 제외한다.
    const isPaid = PAID_STATUSES.has(e.status) && !e.vault_action;
    const usdc = isPaid && e.token === "USDC" ? (parseBaseUnits(e.amount, 6) ?? 0n) : 0n;
    const eth = isPaid && e.token === "ETH" ? (parseBaseUnits(e.amount, 18) ?? 0n) : 0n;
    paidAllUsdc += usdc;

    const proj = (e.project ?? "").trim();
    if (!proj) {
      noProject.push(e);
      paidNoProjectUsdc += usdc;
      continue;
    }
    const g = map.get(proj) ?? { project: proj, rows: [], paidUsdc: 0n, paidEth: 0n, last: 0 };
    g.rows.push(e);
    g.paidUsdc += usdc;
    g.paidEth += eth;
    g.last = Math.max(g.last, e.ts);
    map.set(proj, g);
  }

  const projects = [...map.values()].sort((a, b) => b.last - a.last);
  for (const g of projects) g.rows.sort((a, b) => b.ts - a.ts);
  noProject.sort((a, b) => b.ts - a.ts);

  return { projects, noProject, paidAllUsdc, paidNoProjectUsdc };
}

/** 오늘(로컬 자정 이후) 출금·정산 건수를 센다. */
export function paidTodayCount(entries: HistoryEntry[] | null): number {
  if (!entries) return 0;
  const now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
  return entries.filter((e) => e.ts >= start && PAID_STATUSES.has(e.status) && !e.vault_action).length;
}

/** 날짜 머리글 표기(올해는 연도 생략). */
export function dayHeading(ts: number): string {
  const d = new Date(ts * 1000);
  const thisYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleDateString(locale(), {
    ...(thisYear ? {} : { year: "numeric" }),
    month: "short",
    day: "numeric",
  });
}

/** 설정 한도 칸 판정(빈 문자열·파싱 불가 = unknown, "0" = unlimited, 양수 = set). */
export function limitKind(v: string | undefined): "loading" | "unknown" | "unlimited" | "set" {
  if (v === undefined) return "loading";
  const trimmed = v.trim();
  if (!trimmed) return "unknown";
  const u = parseBaseUnits(trimmed, 6);
  if (u === null) return "unknown";
  if (u === 0n) return "unlimited";
  return "set";
}

/** 정확한 십진 뺄셈(a - b, 바닥 0) — USDC(6자리) 기준. */
export function remainingUsdc(limit: string | undefined, spent: string | undefined): string {
  const a = parseBaseUnits(limit, 6);
  const b = parseBaseUnits(spent, 6);
  if (a === null || b === null) return "—";
  const left = a > b ? a - b : 0n;
  return fmtExact(formatBaseUnits(left, 6));
}

/** 남은 몫 비율(0~1) — 게이지 채움 계산. */
export function remainingRatio(limit: string | undefined, spent: string | undefined): number {
  const a = parseBaseUnits(limit, 6);
  const b = parseBaseUnits(spent, 6);
  if (a === null || b === null || a <= 0n) return 0;
  const left = a > b ? a - b : 0n;
  return Math.min(1, Math.max(0, Number((left * 10_000n) / a) / 10_000));
}

/** USDC 1e-6 정수 합계를 표시 문자열로 변환한다. */
export function fmtUsdcSum(units: bigint): string {
  return fmtExact(formatBaseUnits(units, 6));
}

/** 결제 행의 고유 React/선택 키(상태 전환 시 펼침 유지). */
export function historyEntryKey(e: HistoryEntry, fallbackIndex: number): string {
  if (e.id) return e.id;
  return `${e.ts}|${e.token}|${e.amount}|${e.to}|${e.detail}|${fallbackIndex}`;
}
