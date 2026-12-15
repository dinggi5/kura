// 창 종류 구분 — 메뉴바 팝오버("main")와 독립 큰 창("window").
// 결제 승인 모달·자율 승인은 팝오버에서만 처리하고, 레이아웃 전환은 <html data-win="window"> 로 구분한다.

import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

function label(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

export const isWindow = label() === "window";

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
