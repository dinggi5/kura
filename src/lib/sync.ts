// 다중 창 상태 동기화(Tauri 이벤트 브로드캐스트 + 포커스/가시성 복귀 재조회).

import { useEffect, useRef } from "react";
import { emit, listen } from "@tauri-apps/api/event";

const EVENT = "kura-sync";

export function notifySync(): void {
  emit(EVENT).catch(() => {});
}

export function useSync(reload: () => void): void {
  const ref = useRef(reload);
  ref.current = reload;
  useEffect(() => {
    const run = () => ref.current();
    const off = listen(EVENT, run);
    const onReturn = () => {
      if (!document.hidden) run();
    };
    window.addEventListener("focus", onReturn);
    document.addEventListener("visibilitychange", onReturn);
    return () => {
      void off.then((f) => f());
      window.removeEventListener("focus", onReturn);
      document.removeEventListener("visibilitychange", onReturn);
    };
  }, []);
}

export function useSealChanged(reload: () => void) {
  useEffect(() => {
    const off = listen("seal-changed", reload);
    return () => { void off.then((stop) => stop()); };
  }, [reload]);
}
