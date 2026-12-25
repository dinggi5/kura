import { useCallback, useEffect, useRef, useState } from "react";

export function useCopy(): [boolean, (text: string) => void, string | null] {
  const [copiedText, setCopiedText] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const seq = useRef(0);
  useEffect(() => () => {
    seq.current += 1;
    clearTimeout(timer.current);
  }, []);
  const copy = useCallback((text: string) => {
    const id = ++seq.current;
    clearTimeout(timer.current);
    setCopiedText(null);
    // 실제 클립보드 쓰기가 성공했을 때만 복사됨 상태를 표시한다.
    navigator.clipboard
      ?.writeText(text)
      .then(() => {
        if (seq.current !== id) return;
        setCopiedText(text);
        timer.current = setTimeout(() => {
          if (seq.current === id) setCopiedText(null);
        }, 1400);
      })
      .catch(() => {});
  }, []);
  return [copiedText !== null, copy, copiedText];
}
