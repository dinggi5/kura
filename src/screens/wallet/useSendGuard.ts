// 송금 진행·결과 표시 중 화면 이탈로 송금 해시·확인 안내가 사라지는 것을 막는 가드.

import { useCallback, useRef, useState } from "react";

export function useSendGuard() {
  const sendBusy = useRef(false);
  const [sending, setSending] = useState(false);
  const onSendBusy = useCallback((b: boolean) => {
    sendBusy.current = b;
    setSending(b);
  }, []);
  const unlessSending = useCallback(
    (fn: () => void) => () => {
      if (!sendBusy.current) fn();
    },
    [],
  );
  return { sendBusy, sending, onSendBusy, unlessSending };
}
