// 큰 창 홈 명령 바의 화면 상태 — 전역 단축키(⌘K · Ctrl+K), 송금 채우기 값, 워커 시트를 한곳에서 관리한다.

import { useCallback, useEffect, useRef, useState } from "react";
import type { SendToken } from "@/lib/commandBar";
import type { WorkerRule } from "@/lib/worker";
import { isWindow } from "@/lib/win";

export type SendPrefill = { token: SendToken; to: string; amount: string };

export type WorkerSheet =
  | { kind: "rule"; rule?: WorkerRule; serviceId?: string; runAfterSave?: boolean }
  | { kind: "budget" };

export const isMac = /mac/i.test(navigator.userAgent);

/** 한글 자판에서는 key 가 «ㅏ»로 오므로, 라틴 문자가 아닐 때만 물리 키로 판정한다. */
function isCommandK(e: KeyboardEvent): boolean {
  const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  if (!mod || e.shiftKey || e.altKey) return false;
  return /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() === "k" : e.code === "KeyK";
}

export function useHomeCommand({ blocked, sendOpen, onHome }: { blocked: boolean; sendOpen: boolean; onHome: () => void }) {
  const [sheet, setSheet] = useState<WorkerSheet | null>(null);
  const [prefill, setPrefillState] = useState<SendPrefill | null>(null);
  const [sendKey, setSendKey] = useState(0);
  const setPrefill = useCallback((next: SendPrefill | null) => {
    setPrefillState(next);
    setSendKey((n) => n + 1);
  }, []);
  useEffect(() => {
    if (!sendOpen) setPrefillState(null);
  }, [sendOpen]);
  const inputRef = useRef<HTMLInputElement>(null);
  // 다른 탭에서 눌렀을 때 홈이 그려진 뒤 입력칸이 스스로 포커스를 가져가게 한다.
  const [focusSeq, setFocusSeq] = useState(0);
  const off = blocked || sheet !== null;

  const latest = useRef({ off, onHome });
  latest.current = { off, onHome };
  useEffect(() => {
    if (!isWindow) return;
    const onKey = (e: KeyboardEvent) => {
      if (!isCommandK(e) || latest.current.off) return;
      e.preventDefault();
      latest.current.onHome();
      setFocusSeq((n) => n + 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  useEffect(() => {
    const el = inputRef.current;
    if (focusSeq === 0 || !el) return;
    el.focus();
    el.click();
    // 좁은 창에서는 명령 바가 화면 아래에 있으므로 후보 목록까지 보이게 올린다.
    el.scrollIntoView({ block: "center" });
  }, [focusSeq]);

  return {
    sheet,
    openSheet: setSheet,
    closeSheet: useCallback(() => setSheet(null), []),
    prefill,
    sendKey,
    setPrefill,
    inputRef,
  };
}

export type HomeCommandController = ReturnType<typeof useHomeCommand>;
