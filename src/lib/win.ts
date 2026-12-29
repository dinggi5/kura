// 창 종류 구분 — 메뉴바 팝오버("main")와 독립 큰 창("window").
// 결제 승인 모달·자율 승인은 팝오버에서만 처리하고, 레이아웃 전환은 <html data-win="window"> 로 구분한다.

import { useEffect, useLayoutEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

function label(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

export const windowLabel = label();
export const isWindow = windowLabel === "window";

export function markWindowKind(): void {
  if (isWindow) document.documentElement.dataset.win = "window";
}

const WIDE = "(min-width: 768px)";

export function useWide(): boolean {
  const [wide, setWide] = useState(() => window.matchMedia(WIDE).matches);
  useEffect(() => {
    const mq = window.matchMedia(WIDE);
    const on = () => setWide(mq.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return wide;
}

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
