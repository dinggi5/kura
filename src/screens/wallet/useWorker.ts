// 큰 창 홈의 자동화 워커 상태 — 규칙·상태·최근 실행을 읽고 1회 실행과 일시정지를 맡는다.
// 홈을 보고 있을 때만 조회하지만, 실행 중 표시와 결과는 다른 탭을 다녀와도 남는다.

import { useCallback, useEffect, useRef, useState } from "react";
import { cancelled, friendlyError, withSealPassword } from "@/lib/agents";
import { loadServiceCatalogView, type ServiceEntry } from "@/lib/catalog";
import { t } from "@/lib/i18n";
import { useSync } from "@/lib/sync";
import {
  subscribeWorker, workerApi,
  type WorkerRule, type WorkerRulesView, type WorkerRunRecord, type WorkerStatusView,
} from "@/lib/worker";
import type { SealController } from "./useSeal";

const RECENT_RUNS = 2;

export type WorkerNotice =
  | { kind: "run"; record: WorkerRunRecord }
  | { kind: "error"; text: string }
  | null;

export function useWorker({ enabled, chainId, sessionUnlocked, seal }: {
  enabled: boolean;
  chainId: number;
  sessionUnlocked: boolean;
  seal: SealController;
}) {
  const [rules, setRules] = useState<WorkerRulesView | null>(null);
  const [status, setStatus] = useState<WorkerStatusView | null>(null);
  const [runs, setRuns] = useState<WorkerRunRecord[]>([]);
  const [services, setServices] = useState<ServiceEntry[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [notice, setNotice] = useState<WorkerNotice>(null);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  const busyRef = useRef(false);
  const seq = useRef(0);
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;

  const reload = useCallback(async () => {
    const ticket = ++seq.current;
    const [r, s, h, c] = await Promise.allSettled([
      workerApi.rules(), workerApi.status(), workerApi.runs(RECENT_RUNS), loadServiceCatalogView(true),
    ]);
    if (ticket !== seq.current) return;
    if (r.status === "fulfilled") setRules(r.value);
    if (s.status === "fulfilled") setStatus(s.value);
    if (h.status === "fulfilled") setRuns(h.value.runs);
    if (c.status === "fulfilled") setServices(c.value.services);
    const failed = [r, s, h].find((x) => x.status === "rejected");
    setLoadError(failed ? String(failed.reason) : null);
  }, []);

  useEffect(() => {
    if (!enabled) return;
    void reload();
    const off = subscribeWorker({
      status: (view) => {
        // 이벤트가 진행 중인 조회보다 새 상태이므로 늦게 온 응답이 덮지 않게 다시 읽는다.
        setStatus(view);
        void reload();
      },
      changed: () => void reload(),
    });
    // 다음 실행 예정과 자율 결제 준비 상태는 이벤트 없이도 바뀐다.
    const h = setInterval(() => { if (!document.hidden) void reload(); }, 30_000);
    return () => {
      off();
      clearInterval(h);
      seq.current += 1;
    };
  }, [enabled, reload, chainId, sessionUnlocked]);
  useSync(() => { if (enabled) void reload(); });

  const { ask, block } = seal;
  const run = useCallback(async (rule: Pick<WorkerRule, "id" | "name">) => {
    if (running.current) return;
    running.current = true;
    setRunningId(rule.id);
    setNotice(null);
    try {
      const record = await withSealPassword(ask, t(`${rule.name} 실행`, `Run ${rule.name}`), (password) =>
        workerApi.runOnce(rule.id, password),
      );
      setNotice({ kind: "run", record });
    } catch (e) {
      if (e !== cancelled) setNotice({ kind: "error", text: friendlyError(e, block) });
    } finally {
      running.current = false;
      setRunningId(null);
      if (enabledRef.current) void reload();
    }
  }, [ask, block, reload]);

  const act = useCallback(async (fn: () => Promise<unknown>) => {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    setNotice(null);
    try {
      await fn();
      return true;
    } catch (e) {
      if (e !== cancelled) setNotice({ kind: "error", text: friendlyError(e, block) });
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
      if (enabledRef.current) void reload();
    }
  }, [block, reload]);

  return {
    rules, status, runs, services, loadError, notice, runningId, busy, reload, run,
    clearNotice: useCallback(() => setNotice(null), []),
    setPaused: useCallback((paused: boolean) => act(() => workerApi.setPaused(paused)), [act]),
    restoreKey: useCallback(
      () => act(() => withSealPassword(ask, t("워커 키 다시 만들기", "Recreate worker key"), workerApi.ensureKey)),
      [act, ask],
    ),
    restart: useCallback(() => act(workerApi.restart), [act]),
    resetRules: useCallback(() => act(workerApi.resetRules), [act]),
  };
}

export type WorkerController = ReturnType<typeof useWorker>;
