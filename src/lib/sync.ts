// 다중 창 상태 동기화(Tauri 이벤트 브로드캐스트 + 포커스/가시성 복귀 재조회).

import { useEffect, useRef } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import { windowLabel } from "./win";

const EVENT = "kura-sync";
const SOURCE = `${windowLabel}:${Math.random().toString(36).slice(2)}`;
const RETURN_COALESCE_MS = 120;

export type SyncReason = "sync" | "return";

export function notifySync(): void {
  emit(EVENT, { from: SOURCE }).catch(() => {});
}

/** 다른 창의 동기화 이벤트(자기 창 반향 제외)와 포커스·가시성 복귀를 묶어 구독한다. */
export function subscribeSync(onSync: (reason: SyncReason) => void): () => void {
  const off = listen<{ from?: string } | null>(EVENT, (e) => {
    if (e.payload?.from === SOURCE) return;
    onSync("sync");
  });
  let lastReturn = 0;
  const onReturn = () => {
    if (document.hidden) return;
    const now = Date.now();
    if (now - lastReturn < RETURN_COALESCE_MS) return;
    lastReturn = now;
    onSync("return");
  };
  window.addEventListener("focus", onReturn);
  document.addEventListener("visibilitychange", onReturn);
  return () => {
    void off.then((f) => f());
    window.removeEventListener("focus", onReturn);
    document.removeEventListener("visibilitychange", onReturn);
  };
}

export function useSync(reload: (reason: SyncReason) => void): void {
  const ref = useRef(reload);
  ref.current = reload;
  useEffect(() => subscribeSync((reason) => ref.current(reason)), []);
}

export function useSealChanged(reload: () => void) {
  const ref = useRef(reload);
  ref.current = reload;
  useEffect(() => {
    const off = listen("seal-changed", () => ref.current());
    return () => { void off.then((stop) => stop()); };
  }, []);
}
