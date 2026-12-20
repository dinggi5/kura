// 설정 화면의 틀 — 묶음(Section) · 줄 묶음(RowGroup) · 줄(Row · ToggleRow), 큰 창 목록이 고른 묶음(NavCtx).

import { createContext, useContext, type ReactNode } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { cardBase, enter, Switch } from "@/components/ui";
import { isWindow } from "@/lib/win";

/** 큰 창 왼쪽 목록에서 고른 묶음 이름. 팝오버는 null 이라 모든 묶음을 그린다. */
export const NavCtx = createContext<string | null>(null);

export function Section({
  icon,
  title,
  badge,
  delay = 0,
  children,
}: {
  icon: ReactNode;
  title: string;
  badge?: string;
  delay?: number;
  children: ReactNode;
}) {
  const sel = useContext(NavCtx);
  // 큰 창은 카드 없이 제목과 여백만 두고, 왼쪽 목록에서 고른 묶음 하나만 그린다.
  if (isWindow) {
    if (sel && sel !== title) return null;
    return (
      <motion.section {...enter} className="w-full">
        <div className="flex items-baseline justify-between gap-4">
          <h2 className="text-lg font-semibold tracking-tight text-ink-900">{title}</h2>
          {badge && <span className="text-sm text-ink-500">{badge}</span>}
        </div>
        <div className="mt-5">{children}</div>
      </motion.section>
    );
  }
  return (
    <motion.section
      {...enter}
      transition={{ ...enter.transition, delay }}
      className={cn(cardBase, "px-5 py-5")}
    >
      <div className="flex items-center gap-2">
        {icon}
        <h2 className="text-md font-semibold tracking-tight text-ink-900">{title}</h2>
        {badge && <span className="ml-auto text-sm text-ink-500">{badge}</span>}
      </div>
      <div className="mt-3">{children}</div>
    </motion.section>
  );
}

/** 구분선 없이 색면 하나로 관련 줄을 묶는다. */
export function RowGroup({ children, first = false }: { children: ReactNode; first?: boolean }) {
  return (
    <div
      className={cn(
        "flex flex-col gap-1 p-1.5",
        first ? "mt-0" : "mt-4",
        isWindow ? "rounded-[var(--radius-card)] bg-surface" : "rounded-[var(--radius-control)] bg-bg",
      )}
    >
      {children}
    </div>
  );
}

/** 설정 한 줄 — 제목 · 설명 · 오른쪽 조작. 모든 설정 줄이 이 틀을 쓴다. */
export function Row({
  title,
  desc,
  tone,
  children,
}: {
  title: ReactNode;
  desc?: ReactNode;
  tone?: "danger";
  children?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-3 px-3.5 py-3">
      <div className="min-w-0">
        <p className="text-md font-medium tracking-tight text-ink-900">{title}</p>
        {desc && (
          <p className={cn("mt-0.5 text-sm leading-snug", tone === "danger" ? "text-danger" : "text-ink-500")}>
            {desc}
          </p>
        )}
      </div>
      {children}
    </div>
  );
}

export function ToggleRow({
  title,
  desc,
  checked,
  onToggle,
}: {
  title: string;
  desc?: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <Row title={title} desc={desc}>
      <Switch checked={checked} onToggle={onToggle} label={title} />
    </Row>
  );
}
