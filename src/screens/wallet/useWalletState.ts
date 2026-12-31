// 지갑 메인 화면의 상태 관리·1초/30초 폴링·이벤트 구독·다중 창 동기화 훅.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AgentStatus, Balances, HistoryEntry, SessionStatus, Settings, SpendView,
} from "@/lib/types";
import { chainFromId } from "@/lib/chain";
import { isSealBlocked } from "@/lib/seal";
import { useUpdate } from "@/lib/useUpdate";
import { isWindow } from "@/lib/win";
import { usePendingPayment } from "./usePendingPayment";
import { useSealContext } from "./useSeal";
import { notifySync, useSync } from "@/lib/sync";
import { useLockToggle } from "./useLockToggle";

export const HISTORY_PAGE = 200;
const lockedSession: SessionStatus = {
  unlocked: false,
  remaining_secs: 0,
  auto_limit: "0",
  auto_daily_limit: "0",
  auto_spent_today: "0",
};

export function useWalletState({
  address,
  activeAccount,
  initialBackedUp,
  sendBusy,
  onResetMode,
}: {
  address: string | null;
  activeAccount: number;
  initialBackedUp: boolean;
  sendBusy: React.MutableRefObject<boolean>;
  onResetMode: () => void;
}) {
  const [balances, setBalances] = useState<Balances | null>(null);
  const [balanceError, setBalanceError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [backedUp, setBackedUp] = useState(initialBackedUp);
  // 백업 완료 표식은 단방향(false -> true)이므로 다른 창 동기화 시 true 만 반영한다.
  useEffect(() => {
    if (initialBackedUp) setBackedUp(true);
  }, [initialBackedUp]);

  const [settings, setSettings] = useState<Settings | null>(null);
  const [settingsBroken, setSettingsBroken] = useState(false);
  const [spend, setSpend] = useState<SpendView | null>(null);
  const { reloadLock, ...lock } = useLockToggle(sendBusy, onResetMode);
  const [history, setHistory] = useState<HistoryEntry[] | null>(null);
  // 설정 화면을 여닫아도 업데이트 확인 결과·다운로드 진행을 유지하도록 상위에서 훅을 보관한다.
  const update = useUpdate();
  const seal = useSealContext();
  const [agent, setAgent] = useState<AgentStatus>({ connected: false, client: "" });
  const [ready, setReady] = useState<boolean | null>(null);
  const loadReady = useCallback(() => {
    invoke<boolean>("get_connect_ready")
      .then(setReady)
      .catch(() => {});
  }, []);
  useEffect(() => {
    loadReady();
    const h = setInterval(() => {
      if (!document.hidden) loadReady();
    }, 5000);
    return () => clearInterval(h);
  }, [loadReady]);

  const loadAgent = useCallback(() => {
    invoke<AgentStatus>("get_agent_status")
      .then((s) => setAgent((prev) => (prev.connected === s.connected && prev.client === s.client ? prev : s)))
      .catch(() => {});
  }, []);

  const [session, setSession] = useState<SessionStatus>(lockedSession);
  const canReadSession = seal.check?.state === "unverified" || (!!seal.check && !seal.blocked);
  const canPollBalances = canReadSession;
  const sessionSeq = useRef(0);
  const chain = chainFromId(settings?.chain_id);

  const [historyError, setHistoryError] = useState<string | null>(null);
  const [historyLimit, setHistoryLimit] = useState(HISTORY_PAGE);
  const historyLimitRef = useRef(HISTORY_PAGE);
  // 세대 번호로 늦게 도착한 이전 응답이 최신 응답을 덮어쓰지 않게 한다(최근 요청 실패 시 이전 정상 응답 보존).
  const historySeq = useRef(0);
  const historyShown = useRef(0);
  // 계정·체인 전환 시 이전 응답이 늦게 도착해 새 화면을 덮어쓰지 않도록 세대를 올리고 비운다.
  const resetHistory = useCallback(() => {
    historyShown.current = ++historySeq.current;
    setHistory(null);
    setHistoryError(null);
  }, []);
  const loadHistory = useCallback(() => {
    const seq = ++historySeq.current;
    invoke<HistoryEntry[]>("get_history", { limit: historyLimitRef.current })
      .then((list) => {
        if (seq <= historyShown.current) return;
        historyShown.current = seq;
        setHistory(list);
        setHistoryError(null);
      })
      .catch((e) => {
        if (seq <= historyShown.current) return;
        historyShown.current = seq;
        setHistoryError(String(e));
      });
  }, []);
  const retryHistory = useCallback(() => { setHistoryError(null); loadHistory(); }, [loadHistory]);
  const setHistoryPage = useCallback((limit: number) => {
    historyLimitRef.current = limit;
    setHistoryLimit(limit);
    loadHistory();
  }, [loadHistory]);

  // 수동·배경 잔액 조회를 공통 세대 번호로 직렬화해 체인 전환 직후 옛 응답 덮어쓰기를 막는다.
  const balanceReq = useRef(0);
  const manualBusy = useRef(0);
  const lastBalancePoll = useRef(0);
  const { block: blockSeal } = seal;
  const refreshBalances = useCallback(async () => {
    const req = ++balanceReq.current;
    if (!address || !canPollBalances) {
      setRefreshing(false);
      return;
    }
    lastBalancePoll.current = Date.now();
    manualBusy.current += 1;
    setRefreshing(true);
    setBalanceError(null);
    try {
      const b = await invoke<Balances>("get_balances", { addrHex: address });
      if (balanceReq.current === req) setBalances(b);
    } catch (e) {
      if (isSealBlocked(e)) {
        blockSeal();
        return;
      }
      if (balanceReq.current === req) setBalanceError(String(e));
    } finally {
      manualBusy.current -= 1;
      if (balanceReq.current === req) setRefreshing(false);
    }
  }, [address, canPollBalances, blockSeal]);

  // 배경 잔액 갱신은 오류 시 기존 값을 유지하며, 수동 갱신 중이거나 직전 요청이 진행 중이면 생략한다.
  const silentBusy = useRef(false);
  const refreshBalancesSilent = useCallback(async () => {
    if (!address || !canPollBalances || silentBusy.current || manualBusy.current > 0) return;
    lastBalancePoll.current = Date.now();
    silentBusy.current = true;
    const req = ++balanceReq.current;
    try {
      const b = await invoke<Balances>("get_balances", { addrHex: address });
      if (balanceReq.current === req) {
        setBalances(b);
        setBalanceError(null);
      }
    } catch (e) {
      if (isSealBlocked(e)) blockSeal();
      /* 다음 주기에 재시도 */
    } finally {
      silentBusy.current = false;
    }
  }, [address, canPollBalances, blockSeal]);

  useEffect(() => {
    if (!canPollBalances) {
      balanceReq.current += 1;
      setRefreshing(false);
    }
  }, [canPollBalances]);

  const settingsSeq = useRef(0);
  const settingsShown = useRef(0);
  const spendSeq = useRef(0);
  const spendShown = useRef(0);
  const brokenSeq = useRef(0);
  const brokenShown = useRef(0);

  const reloadSettings = useCallback(async (): Promise<Settings | null> => {
    const seq = ++settingsSeq.current;
    try {
      const res = await invoke<Settings>("get_settings");
      if (seq <= settingsShown.current) return null;
      settingsShown.current = seq;
      setSettings(res);
      return res;
    } catch {
      return null;
    }
  }, []);

  const reloadLimitsMeta = useCallback(() => {
    const bSeq = ++brokenSeq.current;
    invoke<boolean>("settings_file_broken")
      .then((b) => { if (bSeq > brokenShown.current) { brokenShown.current = bSeq; setSettingsBroken(b); } })
      .catch(() => {});
    // 사용액 장부 조회 실패 시 남은 한도가 가득 찬 것처럼 보이지 않도록 null 로 둔다.
    const sSeq = ++spendSeq.current;
    invoke<SpendView>("get_today_spend")
      .then((v) => { if (sSeq > spendShown.current) { spendShown.current = sSeq; setSpend(v); } })
      .catch(() => { if (sSeq > spendShown.current) { spendShown.current = sSeq; setSpend(null); } });
  }, []);

  const loadLimits = useCallback(() => {
    void reloadSettings();
    reloadLimitsMeta();
  }, [reloadSettings, reloadLimitsMeta]);

  useEffect(() => {
    loadLimits();
    void reloadLock();
  }, [loadLimits, reloadLock]);

  // 계정 전환 시 이전 계정의 잔액·내역이 남지 않도록 즉시 초기화한다.
  useEffect(() => {
    setBalances(null);
    setBalanceError(null);
    resetHistory();
  }, [address, activeAccount, resetHistory]);
  // 같은 계정의 주소를 복구한 뒤에는 받기 화면을 유지한다.
  useEffect(() => {
    if (!sendBusy.current) onResetMode();
  }, [activeAccount, sendBusy, onResetMode]);

  // 시작 시 자동 업데이트 확인은 이 창 인스턴스 마운트당 1회만 무음 실행한다.
  const autoCheckDone = useRef(false);
  const autoCheckWanted = settings?.auto_check_update;
  const { check: checkUpdate } = update;
  useEffect(() => {
    if (autoCheckDone.current || autoCheckWanted === undefined) return;
    autoCheckDone.current = true;
    if (autoCheckWanted) void checkUpdate({ silent: true });
  }, [autoCheckWanted, checkUpdate]);

  // 체인 또는 RPC 변경 시 잔액을 비우고, 체인 전환 시에는 이전 체인 내역·응답도 차단한 뒤 재조회한다.
  const chainId = settings?.chain_id;
  const rpcUrl = settings?.rpc_url;
  const balanceSource = useRef<string | null>(null);
  const historyChain = useRef<number | null>(null);
  useEffect(() => {
    if (chainId === undefined) return;
    const source = `${chainId}|${rpcUrl ?? ""}`;
    if (balanceSource.current !== null && balanceSource.current !== source) setBalances(null);
    balanceSource.current = source;
    if (historyChain.current !== chainId) resetHistory();
    historyChain.current = chainId;
    void refreshBalances();
    loadHistory();
  }, [chainId, rpcUrl, activeAccount, refreshBalances, loadHistory, resetHistory]);

  // 창이 보이는 동안 30초 주기로 잔액을 갱신한다(복귀·다중 창 동기화는 useSync 에서 통합 처리).
  useEffect(() => {
    if (!canPollBalances) return;
    const h = setInterval(() => {
      if (!document.hidden) void refreshBalancesSilent();
    }, 30_000);
    return () => clearInterval(h);
  }, [refreshBalancesSilent, canPollBalances]);

  useEffect(() => {
    const off = listen<number>("deposits-changed", () => {
      loadHistory();
      void refreshBalancesSilent();
    });
    return () => {
      void off.then((f) => f());
    };
  }, [loadHistory, refreshBalancesSilent]);

  const fetchSession = useCallback(async (bump: boolean) => {
    if (!canReadSession) return;
    const seq = bump ? ++sessionSeq.current : sessionSeq.current;
    try {
      const s = await invoke<SessionStatus>("session_status");
      if (seq !== sessionSeq.current) return;
      // 숨김 상태에서는 남은 초만 바뀌는 매초 리렌더를 건너뛰고, 가시화 복귀 시 즉시 동기화한다.
      setSession((prev) =>
        prev.unlocked === s.unlocked &&
        prev.verification_required === s.verification_required &&
        prev.daily_limit_required === s.daily_limit_required &&
        (document.hidden || prev.remaining_secs === s.remaining_secs) &&
        prev.auto_limit === s.auto_limit &&
        prev.auto_daily_limit === s.auto_daily_limit &&
        prev.auto_spent_today === s.auto_spent_today ? prev : s,
      );
    } catch {
      // 다음 주기에 다시 확인한다.
    }
  }, [canReadSession]);
  const reloadSession = useCallback(() => fetchSession(true), [fetchSession]);

  // 다른 창 변경·포커스 복귀 시 로컬 상태와 잔액을 동기화한다(복귀 잔액 조회는 5초 스로틀).
  useSync((reason) => {
    loadLimits();
    loadHistory();
    loadReady();
    loadAgent();
    void reloadLock();
    void reloadSession();
    if (reason === "sync" || Date.now() - lastBalancePoll.current >= 5_000) {
      void refreshBalancesSilent();
    }
  });

  // 온체인 확정 결과(x402 정산·되돌려짐·만료 환불 포함)가 기록되면 내역·한도·가시 창 잔액을 갱신한다.
  useEffect(() => {
    const off = listen<number>("history-changed", () => {
      loadHistory();
      loadLimits();
      if (!document.hidden) void refreshBalancesSilent();
    });
    return () => {
      void off.then((f) => f());
    };
  }, [loadHistory, loadLimits, refreshBalancesSilent]);

  const onPaid = useCallback(() => {
    void refreshBalances();
    loadLimits();
    loadHistory();
    notifySync();
  }, [refreshBalances, loadLimits, loadHistory]);
  const payment = usePendingPayment(onPaid, JSON.stringify([activeAccount, address, chain.id]));

  // 1초 폴링: AI 연결 상태(가시 창)·세션 상태·x402 정산 수거(팝오버는 유휴 만료·정산 수거를 숨김 중에도 유지).
  useEffect(() => {
    let readingSession = false;
    const pollSession = async () => {
      if (readingSession) return;
      readingSession = true;
      try {
        await fetchSession(false);
      } finally {
        readingSession = false;
      }
    };
    const tick = () => {
      if (!document.hidden) loadAgent();
      if (!isWindow || !document.hidden) {
        void pollSession();
        invoke<number>("apply_x402_settlements").catch(() => {});
      }
    };
    tick();
    const h = setInterval(tick, 1000);
    return () => clearInterval(h);
  }, [loadAgent, fetchSession, seal.check?.digest, seal.check?.state]);

  useEffect(() => {
    if (!canReadSession) {
      sessionSeq.current++;
      setSession(lockedSession);
    }
  }, [canReadSession]);

  const unlockSession = useCallback(async (password: string) => {
    await invoke("unlock_session", { password });
    void seal.reload();
    notifySync();
    await reloadSession();
  }, [seal.reload, reloadSession]);

  const lockSession = useCallback(async () => {
    try {
      await invoke("lock_session");
    } catch {
      /* 무시 */
    }
    sessionSeq.current++;
    setSession((prev) => ({ ...prev, unlocked: false, remaining_secs: 0 }));
    notifySync();
  }, []);

  return {
    balances: address ? balances : null, balanceError: address ? balanceError : null, refreshing, refreshBalances,
    backedUp, setBackedUp,
    settings, reloadSettings, reloadLimitsMeta, reloadSession, settingsBroken, spend, loadLimits,
    ...lock,
    history, historyError, historyLimit, loadHistory, retryHistory, setHistoryPage,
    update, ...payment, onPaid, agent, ready, loadReady,
    session: canReadSession ? session : lockedSession,
    unlockSession, lockSession, chain,
  };
}

export type WalletState = ReturnType<typeof useWalletState>;
