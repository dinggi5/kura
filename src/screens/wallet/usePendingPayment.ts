import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isWindow } from "@/lib/win";
import { paymentKey } from "@/lib/payment";
import { isSealBlocked } from "@/lib/seal";
import type { PaymentRequest } from "@/lib/types";
import { useSealContext } from "./useSeal";

const readPending = () => invoke<PaymentRequest | null>("get_pending_request");

export function usePendingPayment(onPaid: () => void, contextKey = "") {
  const seal = useSealContext();
  const [{ pending, reviewChanged }, setReview] = useState<{
    pending: PaymentRequest | null; reviewChanged: boolean;
  }>({ pending: null, reviewChanged: false });
  const [blockedKey, setBlockedKey] = useState("");
  const [recoveredKey, setRecoveredKey] = useState("");
  const held = useRef(false);
  const [heldKey, setHeldKey] = useState<string | null>(null);
  const autoTried = useRef(new Set<string>());
  const polling = useRef(false);
  const revision = useRef(0);
  const ready = !!seal.check;
  const autoAllowed = ready && !seal.check?.blocked && !seal.blocked;
  const afterRecovery = useRef(0);
  const wasBlocked = useRef(false);
  const liveKey = pending ? JSON.stringify([paymentKey(pending), contextKey]) : "";
  const liveKeyRef = useRef(liveKey);
  liveKeyRef.current = liveKey;

  const holdPending = useCallback(() => {
    held.current = true;
    setHeldKey(liveKeyRef.current);
  }, []);

  const clearPending = useCallback(() => {
    held.current = false;
    setHeldKey(null);
    revision.current++;
    setReview({ pending: null, reviewChanged: false });
    setBlockedKey("");
    setRecoveredKey("");
  }, []);

  useEffect(() => {
    if (!ready) return;
    if (wasBlocked.current && !seal.blocked) afterRecovery.current = Math.floor(Date.now() / 1000);
    wasBlocked.current = seal.blocked;
    let active = true;
    const show = (next: PaymentRequest | null, ticket: number, changed = false) => {
      if (!active || held.current || ticket !== revision.current) return;
      // 수동 검토에 들어간 요청은 다음 폴링에서도 자율 승인하지 않는다.
      if (next && !isWindow) autoTried.current.add(next.id);
      setReview((prev) => {
        if (prev.pending === next) return prev;
        if (prev.pending && next && paymentKey(prev.pending) === paymentKey(next)) return prev;
        return { pending: next, reviewChanged: changed || (!!next && prev.pending?.id === next.id) };
      });
    };

    async function tick() {
      if (polling.current) return;
      polling.current = true;
      const ticket = revision.current;
      try {
        const req = await readPending();
        if (!active || ticket !== revision.current || held.current) return;
        if (!req || isWindow) return show(req, ticket);
        if (!autoAllowed || req.created <= afterRecovery.current || autoTried.current.has(req.id)) {
          return show(req, ticket);
        }
        autoTried.current.add(req.id);
        show(null, ticket);
        try {
          await invoke("auto_approve_payment", { id: req.id });
          if (active) onPaid();
        } catch (e) {
          if (isSealBlocked(e)) seal.block();
          if (!active || ticket !== revision.current) return;
          const code = String(e);
          if (code.includes("REVIEW_CHANGED")) {
            show(await readPending(), ticket, true);
          } else if (code.includes("SIMULATION_BLOCKED")) {
            setBlockedKey(paymentKey(req));
            show(req, ticket);
          } else if (code.includes("SPEND_RECOVERED")) {
            setRecoveredKey(paymentKey(req));
            show(req, ticket);
          } else if (code.includes("NEEDS_PASSWORD") || isSealBlocked(e)) {
            show(req, ticket);
          } else {
            // 알 수 없는 오류는 현재 대기 요청부터 다시 확인한다.
            show(await readPending(), ticket);
          }
        }
      } catch {
        // 일시적인 읽기 실패는 다음 주기에 다시 확인한다.
      } finally {
        polling.current = false;
      }
    }
    void tick();
    const h = setInterval(tick, 1000);
    return () => { active = false; clearInterval(h); };
  }, [ready, autoAllowed, seal.blocked, seal.block, onPaid]);

  const holding = heldKey !== null;
  const pendingId = (!seal.blocked || holding) && !seal.dialogOpen ? pending?.id : undefined;
  useEffect(() => {
    if (!pendingId || isWindow) return;
    invoke("raise_main_window").catch(() => {});
    return () => { invoke("release_main_window").catch(() => {}); };
  }, [pendingId]);

  return {
    pending, clearPending, holdPending, holding,
    approvalKey: heldKey ?? liveKey,
    reviewChanged,
    simulationBlocked: !!pending && paymentKey(pending) === blockedKey,
    spendRecovered: !!pending && paymentKey(pending) === recoveredKey,
  };
}
