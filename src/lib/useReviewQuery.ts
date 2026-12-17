import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Result<T> = { key: string; data?: T; error?: string };

// 렌더 시 키를 먼저 대조한다. effect 정리 전에도 이전 결과로 제출할 수 없다.
export function useReviewQuery<T>(
  command: string,
  args: Record<string, unknown> | null,
  scope: string,
  delay = 0,
) {
  const [revision, setRevision] = useState(0);
  const payload = JSON.stringify(args);
  const key = JSON.stringify([command, payload, scope, revision]);
  const [result, setResult] = useState<Result<T>>();
  const seq = useRef(0);
  useEffect(() => {
    const ticket = ++seq.current;
    setResult(undefined);
    if (payload === "null") return;
    const timer = setTimeout(() => {
      invoke<T>(command, JSON.parse(payload)).then(
        (data) => { if (ticket === seq.current) setResult({ key, data }); },
        (e) => { if (ticket === seq.current) setResult({ key, error: String(e) || command }); },
      );
    }, delay);
    return () => {
      clearTimeout(timer);
      seq.current++;
    };
  }, [key, command, payload, delay]);
  const current = result?.key === key ? result : undefined;
  return {
    key, data: current?.data, error: current?.error,
    loading: !!args && !current,
    refresh: () => setRevision((n) => n + 1),
  };
}
