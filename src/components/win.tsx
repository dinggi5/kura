// 큰 창 공용 UI 조각 — 부두(Budu) 큰 창 문법과 스위스 그리드 수직 축을 Kura 시맨틱 토큰으로 구현한다.

import { useEffect, useLayoutEffect, useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";

export { RailItem, RailPage } from "./RailPage";

export type TagTone = "ok" | "bad" | "idle" | "accent";

/** 요소의 실제 가로 폭을 추적한다(레일·보조 단 제외 기준). */
export function useWidth<T extends HTMLElement>(): [(el: T | null) => void, number] {
  const [el, setEl] = useState<T | null>(null);
  const [w, setW] = useState(() => (typeof window !== "undefined" ? window.innerWidth : 960));
  useLayoutEffect(() => {
    if (!el) return;
    setW(el.getBoundingClientRect().width);
    const ro = new ResizeObserver(([entry]) => setW(entry.contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, [el]);
  return [setEl, w];
}

/** 로컬 화면 선호(패널 접기 등)를 읽고 쓴다. 저장 불가 환경에서는 메모리 상태만 유지한다. */
export function usePref<T extends string>(key: string, fallback: T): [T, (v: T) => void] {
  const [v, setV] = useState<T>(() => {
    try {
      return (localStorage.getItem(`kura.${key}`) as T | null) ?? fallback;
    } catch {
      return fallback;
    }
  });
  const save = (next: T) => {
    setV(next);
    try {
      localStorage.setItem(`kura.${key}`, next);
    } catch {
      /* 저장 불가 시 현재 세션 상태만 유지 */
    }
  };
  return [v, save];
}

/** 페이지 제목 — 18px 굵게 + 선택 설명·우측 보조 동작. */
export function PageTitle({
  title,
  sub,
  aside,
}: {
  title: ReactNode;
  sub?: ReactNode;
  aside?: ReactNode;
}) {
  return (
    <div className="flex items-start justify-between gap-4">
      <div className="min-w-0">
        <h1 className="text-lg leading-tight font-semibold tracking-tight text-ink-900">{title}</h1>
        {sub && <p className="mt-1.5 text-md leading-relaxed text-ink-500">{sub}</p>}
      </div>
      {aside && <div className="shrink-0 flex items-center gap-1.5">{aside}</div>}
    </div>
  );
}

/** 작은 묶음 눈썹 제목(12px, 중간 회색). */
export function Eyebrow({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("text-sm font-semibold text-ink-500", className)}>{children}</div>;
}

/** 선택 가능한 목록 행 — 선택 시 중립 회색 둥근 면으로 절제해 표시한다. */
export function Selectable({
  on,
  onClick,
  className,
  children,
  label,
}: {
  on: boolean;
  onClick: () => void;
  className?: string;
  children: ReactNode;
  label?: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={on}
      aria-label={label}
      className={cn(
        "w-full text-left rounded-[10px] transition-colors duration-[var(--duration-fast)]",
        on ? "bg-line/80 text-ink-900" : "hover:bg-surface-hover",
        className,
      )}
    >
      {children}
    </button>
  );
}

/** 상태 꼬리표 — ok/accent(토스 블루), bad(위험), idle(중립 회색). */
export function Tag({
  tone,
  children,
  className,
}: {
  tone: TagTone;
  children: ReactNode;
  className?: string;
}) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 h-5 px-2.5 rounded-[var(--radius-pill)] text-sm font-semibold whitespace-nowrap",
        (tone === "ok" || tone === "accent") && "text-ok bg-ok-tint",
        tone === "bad" && "text-danger bg-danger-tint",
        tone === "idle" && "text-ink-500 bg-surface-hover",
        className,
      )}
    >
      {children}
    </span>
  );
}

/** 둥근 아이콘 보조 버튼. */
export function IconButton({
  label,
  onClick,
  on,
  disabled,
  className,
  children,
}: {
  label: string;
  onClick: () => void;
  on?: boolean;
  disabled?: boolean;
  className?: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={label}
      aria-label={label}
      aria-pressed={on}
      className={cn(
        "w-8 h-8 shrink-0 rounded-full grid place-items-center transition-colors duration-[var(--duration-fast)]",
        "disabled:opacity-40 disabled:pointer-events-none",
        on
          ? "bg-line/80 text-ink-900"
          : "text-ink-500 hover:bg-surface hover:text-ink-900",
        className,
      )}
    >
      {children}
    </button>
  );
}

/** 상세 단의 사실 한 줄(이름 / 값). */
export function FactRow({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="py-2">
      <dt className="text-sm text-ink-500">{name}</dt>
      <dd className="mt-0.5 text-md text-ink-900 break-words">{children}</dd>
    </div>
  );
}

/** 정적 회색 자리표시자(지연 로딩 시 레이아웃 흔들림 방지). */
export function Skel({ className }: { className?: string }) {
  return <span aria-hidden className={cn("block rounded-md bg-surface-hover", className)} />;
}

/** 300ms 미만 빠른 로딩에는 표시를 억제해 깜빡임을 막는다. */
export function useDelayed(on: boolean, ms = 300): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!on) {
      setLate(false);
      return;
    }
    const id = setTimeout(() => setLate(true), ms);
    return () => clearTimeout(id);
  }, [on, ms]);
  return on && late;
}
