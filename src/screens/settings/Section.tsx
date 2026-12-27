// 설정 화면의 틀 — 묶음(Section) · 줄 묶음(RowGroup) · 줄(Row · ToggleRow), 큰 창 목록이 고른 묶음(NavCtx).

import { createContext, useContext, type ReactNode } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { cardBase, enter, Switch } from "@/components/ui";
import { PageTitle } from "@/components/win";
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
  // 큰 창은 카드 상자 없이 제목과 단일 수직 축 여백만으로 정리한다.
  if (isWindow) {
    if (sel && sel !== title) return null;
    return (
      <motion.section {...enter} transition={{ ...enter.transition, delay: 0 }} className="w-full mb-8">
        <PageTitle
          title={title}
          aside={badge ? <span className="text-sm text-ink-500">{badge}</span> : undefined}
        />
        <div className="pt-5">{children}</div>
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

/** 큰 창에서는 상자 없이 수직 축에 맞춘 평평한 행 스택, 팝오버에서는 색면 카드로 묶는다. */
export function RowGroup({ children, first = false }: { children: ReactNode; first?: boolean }) {
  return (
    <div
      className={cn(
        "flex flex-col",
        isWindow
          ? cn("gap-1", first ? "mt-0" : "mt-5")
          : cn("gap-1 p-1.5 rounded-[var(--radius-control)] bg-bg", first ? "mt-0" : "mt-4"),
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
    <div
      className={cn(
        "flex items-center justify-between gap-4",
        isWindow ? "px-0 py-3" : "px-3.5 py-3",
      )}
    >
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
  tone,
  checked,
  disabled,
  onToggle,
}: {
  title: string;
  desc?: string;
  tone?: "danger";
  checked: boolean;
  disabled?: boolean;
  onToggle: () => void;
}) {
  return (
    <Row title={title} desc={desc} tone={tone}>
      <Switch checked={checked} disabled={disabled} onToggle={onToggle} label={title} />
    </Row>
  );
}
