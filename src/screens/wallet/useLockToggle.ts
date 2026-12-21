import { useCallback, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t } from "@/lib/i18n";
import { notifySync } from "@/lib/sync";

type LockFailure = { message: string; next: boolean; actual: boolean | null };

export function useLockToggle(sendBusy: React.RefObject<boolean>, onResetMode: () => void) {
  const [locked, setLocked] = useState(false);
  const [failure, setFailure] = useState<LockFailure | null>(null);
  const saving = useRef(false);
  const readSeq = useRef(0);

  const reloadLock = useCallback(async () => {
    if (saving.current) return;
    const seq = ++readSeq.current;
    const actual = await invoke<boolean>("is_locked").catch(() => null);
    if (actual === null || seq !== readSeq.current) return;
    setLocked(actual);
    // 다른 창에서 잠금 상태를 바꾸면 이전 작업의 재시도 버튼을 숨긴다.
    setFailure((prev) => prev && prev.actual !== null && prev.actual !== actual ? null : prev);
  }, []);

  const saveLock = useCallback(async (next: boolean) => {
    if (saving.current) return;
    saving.current = true;
    readSeq.current++;
    try {
      await invoke("set_locked", { locked: next });
      setLocked(next);
      setFailure(null);
      if (next && !sendBusy.current) onResetMode();
    } catch (e) {
      // 파일에 쓰지 못해도 메모리에서는 이미 잠겼을 수 있다.
      const actual = await invoke<boolean>("is_locked").catch(() => null);
      if (actual !== null) setLocked(actual);
      if (actual && !locked && !sendBusy.current) onResetMode();
      const message = actual && next
        ? t(
            "긴급 잠금은 켜졌지만 파일에 저장하지 못했습니다. 다시 저장해 주십시오.",
            "Emergency lock is on, but couldn't be saved. Try saving again.",
          )
        : String(e);
      setFailure({ message, next, actual });
    } finally {
      saving.current = false;
      notifySync();
    }
  }, [locked, sendBusy, onResetMode]);

  return {
    locked, reloadLock,
    lockError: failure?.message ?? null,
    toggleLock: () => saveLock(!locked),
    retryLock: () => {
      if (!failure) return;
      setFailure(null);
      return saveLock(failure.next);
    },
    dismissLockError: () => setFailure(null),
  };
}
