// 큰 창 하위 화면의 두 단 틀 — 왼쪽 묶음 목록(늘 열림) / 오른쪽 고른 묶음 본문.

import type { ReactNode } from "react";
import { cn } from "@/lib/cn";

export function RailPage({
  title,
  nav,
  children,
}: {
  title: string;
  nav: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex h-screen min-w-0 bg-bg">
      {/* macOS 오버레이 신호등과 겹치지 않도록 아이콘 레일과 같은 위 여백(pt-12)을 둔다. */}
      <nav aria-label={title} className="h-full w-[208px] shrink-0 overflow-y-auto bg-surface px-3 pt-12 pb-6">
        <h1 className="px-3 mb-2 text-sm font-semibold text-ink-500">{title}</h1>
        {nav}
      </nav>
      <section className="flex-1 min-w-0 h-full overflow-y-auto px-6 min-[1100px]:px-10 pt-12 pb-12">
        <div className="w-full max-w-[600px]">{children}</div>
      </section>
    </div>
  );
}

/** 목록 한 줄 — 고르면 한 단 짙은 면. */
export function RailItem({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-current={on ? "page" : undefined}
      className={cn(
        "w-full text-left px-3 py-2 rounded-[var(--radius-control)] text-md tracking-tight",
        "transition-colors duration-[var(--duration-fast)]",
        on ? "bg-surface-hover font-semibold text-ink-900" : "text-ink-700 hover:bg-surface-hover",
      )}
    >
      {children}
    </button>
  );
}
