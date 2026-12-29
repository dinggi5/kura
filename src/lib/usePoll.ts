// 주기 조회 훅 — 늦게 도착한 이전 응답은 버리고, 실패는 따로 알린다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useSync } from "./sync";

export function usePoll<T>(command: string, intervalMs = 3000, enabled = true) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);

  const refresh = useCallback(() => {
    if (!enabled) return;
    const ticket = ++seq.current;
    invoke<T>(command).then(
      (next) => {
        if (ticket !== seq.current) return;
        setData(next);
        setError(null);
      },
      (e) => {
        // 읽기 실패를 빈 값으로 숨기면 등록된 상태를 «없음» 으로 잘못 보여 준다.
        if (ticket === seq.current) setError(String(e));
      },
    );
  }, [command, enabled]);

  useEffect(() => {
    if (!enabled) return;
    refresh();
    const h = setInterval(() => {
      if (!document.hidden) refresh();
    }, intervalMs);
    return () => {
      seq.current += 1;
      clearInterval(h);
    };
  }, [refresh, intervalMs, enabled]);
  useSync(refresh);

  return { data, error, refresh };
}
