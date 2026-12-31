// 어려운 기능(온체인 금고 · AI 연결) 옆의 ? 도움말 힌트 표시 선호 저장소.
// 기본값은 켜짐이며, 설정 → 앱에서 끄고 켤 수 있고 다중 창 간 즉시 동기화된다.

import { useCallback, useEffect, useState } from "react";
import { notifySync, useSync } from "./sync";

const KEY = "kura.help-hints";
const LOCAL_EVENT = "kura-help-hints-change";

export function readHelpHints(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    return true;
  }
}

export function writeHelpHints(enabled: boolean): void {
  try {
    localStorage.setItem(KEY, enabled ? "on" : "off");
  } catch {
    /* 저장 불가 시 현재 메모리 상태만 유지 */
  }
  window.dispatchEvent(new Event(LOCAL_EVENT));
  notifySync();
}

export function useHelpHints(): [boolean, (enabled: boolean) => void] {
  const [enabled, setEnabled] = useState<boolean>(() => readHelpHints());

  const sync = useCallback(() => {
    setEnabled(readHelpHints());
  }, []);

  useSync(sync);
  useEffect(() => {
    window.addEventListener(LOCAL_EVENT, sync);
    return () => window.removeEventListener(LOCAL_EVENT, sync);
  }, [sync]);

  const update = useCallback((next: boolean) => {
    setEnabled(next);
    writeHelpHints(next);
  }, []);

  return [enabled, update];
}
