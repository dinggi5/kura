import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { t } from "@/lib/i18n";
import { isSealBlocked, isSealNeedsUnlock, isSealStale, sealCheck } from "@/lib/seal";
import { notifySync, useSealChanged, useSync } from "@/lib/sync";
import type { SealCheck } from "@/lib/types";
import { isWindow } from "@/lib/win";

type Prompt = { id: number; title: string; finish: (password: string | null) => void };
const openEvent = "open-seal-review";
const unavailable: SealCheck = {
  state: "unreadable", blocked: true, items: [], owner: null, digest: null, can_restore: false, can_accept: false,
};

export const cancelled = Symbol("cancelled");

export function useSeal() {
  const [check, setCheck] = useState<SealCheck | null>(null);
  const [dismissed, setDismissed] = useState<string>();
  const [prompt, setPrompt] = useState<Prompt>();
  const [openError, setOpenError] = useState(false);
  const seq = useRef(0);
  const mounted = useRef(false);
  const queue = useRef<Prompt[]>([]);
  const nextId = useRef(0);
  const active = useRef<SealCheck | null>(null);

  const cancelPrompts = useCallback(() => {
    queue.current.splice(0).forEach((p) => p.finish(null));
    setPrompt(undefined);
  }, []);

  const apply = useCallback((next: SealCheck) => {
    if (!mounted.current) return;
    const prev = active.current;
    if (prev?.digest !== next.digest || prev?.state !== next.state) {
      cancelPrompts();
      setDismissed(undefined);
    }
    active.current = next;
    setCheck(next);
  }, [cancelPrompts]);

  const reload = useCallback(async () => {
    const ticket = ++seq.current;
    const next = await sealCheck().catch(() => unavailable);
    if (ticket === seq.current) apply(next);
  }, [apply]);

  useEffect(() => {
    mounted.current = true;
    void reload();
    return () => {
      mounted.current = false;
      seq.current++;
      cancelPrompts();
    };
  }, [reload, cancelPrompts]);
  useSync(reload);
  useSealChanged(reload);
  useEffect(() => {
    if (!isWindow) return;
    const off = listen(openEvent, () => { setDismissed(undefined); void reload(); });
    return () => { void off.then((stop) => stop()); };
  }, [reload]);

  const show = async () => {
    setOpenError(false);
    if (isWindow) {
      setDismissed(undefined);
      await reload();
      return;
    }
    try {
      await invoke("open_app_window");
      await emit(openEvent);
    } catch {
      setOpenError(true);
    }
  };

  const block = useCallback(() => {
    apply(unavailable);
    void reload();
  }, [apply, reload]);

  const recovered = useCallback((next: SealCheck) => {
    seq.current++;
    apply(next);
    notifySync();
    void reload();
  }, [apply, reload]);

  // 작업마다 새 입력을 요구한다. 같은 렌더 안에서 들어온 요청도 순서대로 처리한다.
  const ask = useCallback((title: string) => new Promise<string | null>((finish) => {
    if (!mounted.current || needsRecovery(active.current)) return finish(null);
    const item = { title, finish, id: ++nextId.current };
    queue.current.push(item);
    if (queue.current.length === 1) setPrompt(item);
  }), []);

  function answer(id: number, password: string | null) {
    if (queue.current[0]?.id !== id) return;
    queue.current.shift()!.finish(password);
    setPrompt(queue.current[0]);
  }

  async function protectedEdit<T>(
    command: "save_settings_edit" | "set_settings" | "remove_trusted_addr" | "remove_trusted_seller",
    args: Record<string, unknown>,
    title: string,
    validate?: () => Promise<void>,
  ) {
    try {
      try {
        await validate?.();
        return await invoke<T>(command, args);
      } catch (e) {
        if (!isSealNeedsUnlock(e)) throw e;
        const password = await ask(title);
        if (!password) throw cancelled;
        await validate?.();
        return await invoke<T>(command, { ...args, password });
      }
    } catch (e) {
      if (isSealBlocked(e)) {
        block();
        throw t("설정 보호를 먼저 확인하십시오.", "Review settings protection first.");
      }
      if (isSealNeedsUnlock(e)) {
        throw t("설정을 저장하지 못했습니다. 비밀번호를 확인하십시오.", "Couldn't save settings. Check your password.");
      }
      if (isSealStale(e)) {
        void reload();
        throw t("설정이 바뀌었습니다. 다시 확인하십시오.", "Settings changed. Review them again.");
      }
      throw e;
    }
  }

  // unverified는 첫 비밀번호 검증 대기 상태다. 자율 결제는 막고 수동 검증만 허용한다.
  const blocked = needsRecovery(check);
  const key = JSON.stringify([check?.state, check?.digest]);
  const recoveryOpen = isWindow && blocked && dismissed !== key;
  return {
    check, reload, block, blocked, recovered, show, openError, recoveryOpen, protectedEdit, ask,
    prompt, answer, dismiss: () => setDismissed(key), dialogOpen: recoveryOpen || !!prompt,
  };
}

function needsRecovery(check: SealCheck | null) {
  return !!check && check.state !== "unverified" && (check.blocked || check.state !== "ok");
}

export type SealController = ReturnType<typeof useSeal>;
export const SealContext = createContext<SealController | null>(null);
export function useSealContext() {
  const seal = useContext(SealContext);
  if (!seal) throw new Error("SealContext");
  return seal;
}
