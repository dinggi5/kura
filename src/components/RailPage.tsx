// 큰 창 하위 화면 2단 틀 — 228px 회색 목록 단(bg-surface) + 하단 navFooter 슬롯 / 흰 본문(bg-bg).

import type { ReactNode } from "react";
import { cn } from "@/lib/cn";

export function RailPage({
  title,
  nav,
  navFooter,
  children,
}: {
  title: ReactNode;
  nav: ReactNode;
  navFooter?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {/* 아이콘 레일 구분선(top-14)과 같은 상단 여백(pt-14)으로 수직 리듬을 맞춘다. */}
      <nav
        aria-label={typeof title === "string" ? title : undefined}
        className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-14 pb-6 flex flex-col"
      >
        <div className="px-3 mb-2 text-sm font-semibold text-ink-500">{title}</div>
        <div className="flex-1">{nav}</div>
        {navFooter && <div className="mt-4 pt-2 shrink-0">{navFooter}</div>}
      </nav>
      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-14 pb-12">
        {children}
      </section>
    </div>
  );
}

/** 2단 목록의 선택 가능한 항목 — 선택 시 중립 회색 둥근 면. */
export function RailItem({
  on,
  onClick,
  children,
}: {
  on: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-current={on ? "page" : undefined}
      className={cn(
        "w-full text-left px-3 py-2 rounded-[10px] text-md tracking-tight",
        "transition-colors duration-[var(--duration-fast)]",
        on ? "bg-line/80 font-semibold text-ink-900" : "text-ink-700 hover:bg-surface-hover",
      )}
    >
      {children}
    </button>
  );
}
