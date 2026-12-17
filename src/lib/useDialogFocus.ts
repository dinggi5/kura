import { useEffect, useRef } from "react";

// 중첩 모달에서 최상위 모달만 Escape 키를 처리하도록 활성 모달 스택을 유지한다.
const dialogStack: HTMLElement[] = [];

/** 모달 열림 시 초기 포커스·최상위 Escape 닫기·닫힘 후 이전 포커스 복원을 처리한다. */
export function useDialogFocus(onEscape?: () => void) {
  const ref = useRef<HTMLElement>(null);
  const escRef = useRef(onEscape);
  escRef.current = onEscape;

  // autoFocus 입력이 포커스를 가로채기 전(초기 렌더 시점)에 복원 대상 요소를 캡처한다.
  const captured = useRef(false);
  const prevRef = useRef<HTMLElement | null>(null);
  if (!captured.current) {
    captured.current = true;
    prevRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  useEffect(() => {
    const el = ref.current;
    if (el) {
      dialogStack.push(el);
      if (!el.contains(document.activeElement)) el.focus();
    }
    const onKey = (e: KeyboardEvent) => {
      if (!el || (e.key !== "Escape" && e.key !== "Tab")) return;
      if (dialogStack[dialogStack.length - 1] !== el || el.closest("[inert]")) return;
      if (e.key === "Tab") {
        const controls = Array.from(el.querySelectorAll<HTMLElement>(
          'a[href],button,input,select,textarea,[tabindex]',
        )).filter((node) => node.tabIndex >= 0 && !node.matches(":disabled") &&
          !node.closest("[inert]") && node.getClientRects().length);
        const first = controls[0] ?? el;
        const last = controls[controls.length - 1] ?? el;
        const active = document.activeElement;
        if (!el.contains(active) || active === el || active === (e.shiftKey ? first : last)) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
        return;
      }
      if (escRef.current) {
        e.preventDefault();
        escRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (el) {
        const idx = dialogStack.lastIndexOf(el);
        if (idx !== -1) dialogStack.splice(idx, 1);
      }
      const prev = prevRef.current;
      requestAnimationFrame(() => {
        const top = dialogStack[dialogStack.length - 1];
        if (prev?.isConnected && !prev.closest("[inert]") && (!top || top.contains(prev))) prev.focus();
        else if (top && !top.contains(document.activeElement)) top.focus();
      });
    };
  }, []);

  return ref;
}
