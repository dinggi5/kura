// 창이 가려지거나 포커스를 잃는 순간을 알린다. 화면에 남은 비밀번호·복구 단어를 지우거나 가리는 데 쓴다.

import { useEffect, useRef, useState } from "react";

/** 창이 숨겨지면(팝오버 닫힘·최소화) `onHidden`을 부른다. */
export function useWindowHidden(onHidden: () => void): void {
  const ref = useRef(onHidden);
  ref.current = onHidden;
  useEffect(() => {
    const check = () => {
      if (document.hidden) ref.current();
    };
    document.addEventListener("visibilitychange", check);
    return () => document.removeEventListener("visibilitychange", check);
  }, []);
}

/** 창이 보이는 동안 참이고, 포커스를 잃으면 다시 포커스를 받을 때까지 거짓이다. */
export function useWindowFocused(): boolean {
  // 웹뷰가 첫 응답자가 아니면 창이 앞에 있어도 hasFocus()가 거짓일 수 있어 시작값은 가시성만 본다.
  const [focused, setFocused] = useState(() => !document.hidden);
  useEffect(() => {
    // 다시 보이기만 하고 포커스가 없을 수 있으므로(Space 전환) 되살리는 일은 focus에만 맡긴다.
    const back = () => setFocused(!document.hidden);
    const away = () => setFocused(false);
    const hidden = () => {
      if (document.hidden) away();
    };
    window.addEventListener("focus", back);
    window.addEventListener("blur", away);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("focus", back);
      window.removeEventListener("blur", away);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);
  return focused;
}
