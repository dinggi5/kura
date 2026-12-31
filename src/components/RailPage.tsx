// 큰 창 하위 화면 2단 틀 — 넓은 폭(>=690px)은 228px 회색 목록 단(bg-surface) + 하단 navFooter / 흰 본문(bg-bg),
// 좁은 폭(<690px)에서는 목록을 상단 compactNav로 접어 본문 가독성을 유지한다.

import type { ReactNode } from "react";
import { useWidth } from "@/lib/win";

export function RailPage({
  title,
  nav,
  compactNav,
  navFooter,
  children,
}: {
  title: ReactNode;
  nav: ReactNode;
  /** 본문 가용 폭이 690px 미만일 때 왼쪽 목록 대신 상단에 표시하는 축약 탐색(드롭다운 등). */
  compactNav?: ReactNode;
  navFooter?: ReactNode;
  children: ReactNode;
}) {
  const [pageRef, pageW] = useWidth<HTMLDivElement>();
  const wide = pageW >= 690;

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {wide && (
        <nav
          aria-label={typeof title === "string" ? title : undefined}
          className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-[calc(var(--window-top)-4px)] pb-6 flex flex-col"
        >
          <div className="px-3 mb-2 text-sm font-semibold text-ink-500">{title}</div>
          <div className="flex-1">{nav}</div>
          {navFooter && <div className="mt-4 pt-2 shrink-0">{navFooter}</div>}
        </nav>
      )}
      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-[calc(var(--window-top)-4px)] pb-12">
        {!wide && compactNav && <div className="mb-6">{compactNav}</div>}
        {children}
        {!wide && navFooter && <div className="mt-8 pt-4 border-t border-line max-w-[680px]">{navFooter}</div>}
      </section>
    </div>
  );
}
