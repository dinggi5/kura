import { useCallback, useEffect, useRef, useState } from "react";

export function useCopy(): [boolean, (text: string) => void] {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = useCallback((text: string) => {
    clearTimeout(timer.current);
    setCopied(false);
    // 실제 클립보드 쓰기가 성공했을 때만 복사됨 상태를 표시한다.
    navigator.clipboard
      ?.writeText(text)
      .then(() => {
        setCopied(true);
        timer.current = setTimeout(() => setCopied(false), 1400);
      })
      .catch(() => {});
  }, []);
  return [copied, copy];
}
