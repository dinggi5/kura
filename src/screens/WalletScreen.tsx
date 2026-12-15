// 지갑 메인 화면 — 잔액·받기·보내기 카드, 헤더, 배너 및 1초 폴링(AI 연결·세션·결제 요청).

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AnimatePresence } from "framer-motion";
import {
  ArrowDownLeft,
  ArrowUpRight,
  ChevronDown,
  HelpCircle,
  History,
  KeyRound,
  Maximize2,
  Settings as SettingsIcon,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import type {
  Account,
  AgentStatus,
  Balances,
  HistoryEntry,
  PaymentRequest,
  SessionStatus,
  Settings,
  SpendView,
  WalletStatus,
} from "@/lib/types";
import { cn } from "@/lib/cn";
import { accountName } from "@/lib/format";
import { chainFromId, ChainProvider, isLegacyArcChain } from "@/lib/chain";
import { useCopy } from "@/lib/useCopy";
import { clearWelcomePending, isWelcomePending } from "@/lib/welcome";
import { shell, ActionButton, AgentBadge, HeaderIconButton } from "@/components/ui";
import { AccountSheet } from "@/components/AccountSheet";
import { BalanceCard } from "@/components/BalanceCard";
import { ReceiveCard } from "@/components/ReceiveCard";
import { SendCard } from "@/components/SendCard";
import { PaymentApprovalModal } from "@/components/PaymentApprovalModal";
import {
  ApprovalElsewhereBanner,
  BackupNag,
  LegacyArcBanner,
  LockBanner,
  SettingsBrokenBanner,
  UpdateBanner,
} from "@/components/banners";
import { useUpdate } from "@/lib/useUpdate";
import { SessionBar, UnlockSessionModal } from "@/components/SessionBar";
import { BackupFlow } from "@/screens/BackupFlow";
import { ConnectScreen } from "@/screens/ConnectScreen";
import { HelpScreen } from "@/screens/HelpScreen";
import { HistoryScreen } from "@/screens/HistoryScreen";
import { SettingsScreen } from "@/screens/SettingsScreen";
import { WelcomeTour } from "@/screens/WelcomeTour";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { notifySync, useSync } from "@/lib/sync";

type Mode = "balance" | "receive" | "send";


const HISTORY_PAGE = 200;
export function WalletScreen({
  address,
  initialBackedUp,
  accounts,
  active,
  onAccountsChange,
}: {
  address: string;
  initialBackedUp: boolean;
  accounts: Account[];
  active: number;
  onAccountsChange: (status: WalletStatus) => void;
}) {
  const [mode, setMode] = useState<Mode>("balance");
  const [showAccounts, setShowAccounts] = useState(false);
  const account: Account =
    accounts.find((a) => a.index === active) ?? { index: active, address, label: "" };
  const [copied, copy] = useCopy();
  const [balances, setBalances] = useState<Balances | null>(null);
  const [balanceError, setBalanceError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [backedUp, setBackedUp] = useState(initialBackedUp);
  // 백업 완료 표식은 단방향(false -> true)이므로 다른 창 동기화 시 true 만 반영한다.
  useEffect(() => {
    if (initialBackedUp) setBackedUp(true);
  }, [initialBackedUp]);
  const [showBackup, setShowBackup] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [settingsBroken, setSettingsBroken] = useState(false);
  const [spend, setSpend] = useState<SpendView | null>(null);
  const [locked, setLocked] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [history, setHistory] = useState<HistoryEntry[] | null>(null);
  const [showHelp, setShowHelp] = useState(false);
  const [showConnect, setShowConnect] = useState(false);
  // 환영 투어를 메인 화면 위 오버레이로 띄워 투어 중에도 결제 폴링·하트비트·승인 모달을 유지한다.
  const [showTour, setShowTour] = useState(() => isWelcomePending(address));
  // 설정 화면을 여닫아도 업데이트 확인 결과·다운로드 진행을 유지하도록 상위에서 훅을 보관한다.
  const update = useUpdate();
  const [pending, setPending] = useState<PaymentRequest | null>(null);
  const [agent, setAgent] = useState<AgentStatus>({ connected: false, client: "" });
  const [ready, setReady] = useState<boolean | null>(null);
  const loadReady = useCallback(() => {
    invoke<boolean>("get_connect_ready")
      .then(setReady)
      .catch(() => {});
  }, []);
  useEffect(() => {
    loadReady();
    const h = setInterval(loadReady, 5000);
    return () => clearInterval(h);
  }, [loadReady]);
  const [session, setSession] = useState<SessionStatus>({ unlocked: false, remaining_secs: 0, auto_limit: "0" });
  const [showUnlock, setShowUnlock] = useState(false);
  // 요청별 자율 승인 1회 시도 가드(중복 시도 및 모달 깜빡임 방지).
  const autoTried = useRef<Set<string>>(new Set());
  const autoBusy = useRef<string | null>(null);

  const chain = chainFromId(settings?.chain_id);

  const [historyLimit, setHistoryLimit] = useState(HISTORY_PAGE);
  const historyLimitRef = useRef(HISTORY_PAGE);
  // 세대 번호로 늦게 도착한 이전 응답이 최신 응답을 덮어쓰지 않게 한다(최근 요청 실패 시 이전 정상 응답 보존).
  const historySeq = useRef(0);
  const historyShown = useRef(0);
  const loadHistory = useCallback(() => {
    const seq = ++historySeq.current;
    invoke<HistoryEntry[]>("get_history", { limit: historyLimitRef.current })
      .then((list) => {
        if (seq > historyShown.current) {
          historyShown.current = seq;
          setHistory(list);
        }
      })
      .catch(() => {});
  }, []);
  const setHistoryPage = useCallback(
    (limit: number) => {
      historyLimitRef.current = limit;
      setHistoryLimit(limit);
      loadHistory();
    },
    [loadHistory],
  );

  const toggleLock = useCallback(async () => {
    const next = !locked;
    try {
      await invoke("set_locked", { locked: next });
      setLocked(next);
      // 진행 중인 송금 결과 화면은 유지한다(실제 제출은 백엔드가 차단).
      if (next && !sendBusy.current) setMode("balance");
      notifySync();
    } catch {
      /* 무시 */
    }
  }, [locked]);

  // 수동·배경 잔액 조회를 공통 세대 번호로 직렬화해 체인 전환 직후 옛 응답 덮어쓰기를 막는다.
  const balanceReq = useRef(0);
  const manualBusy = useRef(0);
  const refreshBalances = useCallback(async () => {
    const req = ++balanceReq.current;
    manualBusy.current += 1;
    setRefreshing(true);
    setBalanceError(null);
    try {
      const b = await invoke<Balances>("get_balances", { addrHex: address });
      if (balanceReq.current === req) setBalances(b);
    } catch (e) {
      if (balanceReq.current === req) setBalanceError(String(e));
    } finally {
      manualBusy.current -= 1;
      if (balanceReq.current === req) setRefreshing(false);
    }
  }, [address]);

  // 배경 잔액 갱신은 오류 시 기존 값을 유지하며, 수동 갱신 중이거나 직전 요청이 진행 중이면 생략한다.
  const silentBusy = useRef(false);
  const refreshBalancesSilent = useCallback(async () => {
    if (silentBusy.current || manualBusy.current > 0) return;
    silentBusy.current = true;
    const req = ++balanceReq.current;
    try {
      const b = await invoke<Balances>("get_balances", { addrHex: address });
      if (balanceReq.current === req) {
        setBalances(b);
        setBalanceError(null);
      }
    } catch {
      /* 다음 주기에 재시도 */
    } finally {
      silentBusy.current = false;
    }
  }, [address]);

  const loadLimits = useCallback(() => {
    invoke<Settings>("get_settings").then(setSettings).catch(() => {});
    invoke<boolean>("settings_file_broken").then(setSettingsBroken).catch(() => {});
    // 사용액 장부 조회 실패 시 남은 한도가 가득 찬 것처럼 보이지 않도록 null 로 둔다.
    invoke<SpendView>("get_today_spend").then(setSpend).catch(() => setSpend(null));
  }, []);

  useEffect(() => {
    void refreshBalances();
    loadLimits();
    invoke<boolean>("is_locked").then(setLocked).catch(() => {});
  }, [refreshBalances, loadLimits]);

  // 송금 진행·결과 표시 중 화면 이탈로 송금 해시·확인 안내가 사라지는 것을 막는다.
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
  const closeSend = useCallback(() => setMode("balance"), []);

  // 계정 전환 시 이전 계정의 잔액·내역이 남지 않도록 즉시 초기화한다.
  useEffect(() => {
    setBalances(null);
    setBalanceError(null);
    setHistory(null);
    if (!sendBusy.current) setMode("balance");
  }, [address]);

  // 시작 시 자동 업데이트 확인은 이 창 인스턴스 마운트당 1회만 무음 실행한다.
  const autoCheckDone = useRef(false);
  const autoCheckWanted = settings?.auto_check_update;
  const { check: checkUpdate } = update;
  useEffect(() => {
    if (autoCheckDone.current || autoCheckWanted === undefined) return;
    autoCheckDone.current = true;
    if (autoCheckWanted) void checkUpdate({ silent: true });
  }, [autoCheckWanted, checkUpdate]);

  // 체인 또는 RPC 변경 시 이전 체인 잔액이 남지 않도록 비우고 재조회한다.
  const chainId = settings?.chain_id;
  const rpcUrl = settings?.rpc_url;
  const balanceSource = useRef<string | null>(null);
  useEffect(() => {
    if (chainId === undefined) return;
    const source = `${chainId}|${rpcUrl ?? ""}`;
    if (balanceSource.current !== null && balanceSource.current !== source) setBalances(null);
    balanceSource.current = source;
    void refreshBalances();
    loadHistory();
  }, [chainId, rpcUrl, refreshBalances, loadHistory]);

  // 창이 보이는 동안 30초 주기로 잔액을 갱신하고, 복귀 시 설정 재조회 및 5초 스로틀 잔액 갱신을 수행한다.
  useEffect(() => {
    let last = 0;
    const tick = () => {
      if (document.hidden) return;
      last = Date.now();
      void refreshBalancesSilent();
    };
    const h = setInterval(tick, 30_000);
    const onReturn = () => {
      if (document.hidden) return;
      loadLimits();
      if (Date.now() - last < 5_000) return;
      last = Date.now();
      void refreshBalancesSilent();
    };
    document.addEventListener("visibilitychange", onReturn);
    window.addEventListener("focus", onReturn);
    return () => {
      clearInterval(h);
      document.removeEventListener("visibilitychange", onReturn);
      window.removeEventListener("focus", onReturn);
    };
  }, [refreshBalancesSilent, loadLimits]);

  useEffect(() => {
    const off = listen<number>("deposits-changed", () => {
      loadHistory();
      void refreshBalancesSilent();
    });
    return () => {
      void off.then((f) => f());
    };
  }, [loadHistory, refreshBalancesSilent]);

  // 다른 창 변경·포커스 복귀 시 로컬 상태와 잔액을 동기화한다.
  useSync(() => {
    loadLimits();
    loadHistory();
    invoke<boolean>("is_locked").then(setLocked).catch(() => {});
    void refreshBalancesSilent();
  });

  // 온체인 확정 결과(되돌려짐·만료 환불 포함)가 기록되면 내역과 한도를 갱신한다.
  useEffect(() => {
    const off = listen<number>("history-changed", () => {
      loadHistory();
      loadLimits();
    });
    return () => {
      void off.then((f) => f());
    };
  }, [loadHistory, loadLimits]);

  // 1초 폴링: AI 연결 상태·세션 상태·x402 정산 반영·결제 요청(자율 승인 우선 시도 후 수동 모달).
  useEffect(() => {
    let active = true;
    const tick = async () => {
      invoke<AgentStatus>("get_agent_status")
        .then((s) => {
          if (active) setAgent((prev) => (prev.connected === s.connected && prev.client === s.client ? prev : s));
        })
        .catch(() => {});
      invoke<SessionStatus>("session_status")
        .then((s) => {
          if (active)
            setSession((prev) =>
              prev.unlocked === s.unlocked &&
              prev.remaining_secs === s.remaining_secs &&
              prev.auto_limit === s.auto_limit
                ? prev
                : s,
            );
        })
        .catch(() => {});
      invoke<number>("apply_x402_settlements")
        .then((n) => {
          if (active && n > 0) {
            loadHistory();
            void refreshBalances();
          }
        })
        .catch(() => {});

      let r: PaymentRequest | null = null;
      try {
        r = await invoke<PaymentRequest | null>("get_pending_request");
      } catch {
        return;
      }
      if (!active) return;
      if (!r) {
        if (autoBusy.current === null) setPending(null);
        return;
      }
      // 큰 창에서는 승인 모달을 띄우지 않고 팝오버 이동 배너만 표시한다.
      if (isWindow) {
        const req = r;
        setPending((prev) => (prev?.id === req.id ? prev : req));
        return;
      }
      if (autoBusy.current === r.id) return;
      if (autoTried.current.has(r.id)) {
        const req = r;
        setPending((prev) => (prev?.id === req.id ? prev : req));
        return;
      }
      autoTried.current.add(r.id);
      autoBusy.current = r.id;
      const req = r;
      try {
        await invoke("auto_approve_payment", { id: req.id });
        if (active) {
          setPending(null);
          void refreshBalances();
          loadLimits();
          loadHistory();
          notifySync();
        }
      } catch {
        // 자율 승인은 요청 ID당 1회만 시도해 실패 시 항상 수동 승인으로 폴백한다.
        if (active) setPending(req);
      } finally {
        autoBusy.current = null;
      }
    };
    void tick();
    const h = setInterval(() => void tick(), 1000);
    return () => {
      active = false;
      clearInterval(h);
    };
  }, [refreshBalances, loadLimits, loadHistory]);

  // macOS 14+ 포커스 제한을 우회하기 위해 승인 대기 중 창을 최상위 고정한다.
  const pendingId = pending?.id;
  useEffect(() => {
    if (!pendingId || isWindow) return;
    invoke("raise_main_window").catch(() => {});
    return () => {
      invoke("release_main_window").catch(() => {});
    };
  }, [pendingId]);

  const unlockSession = useCallback(async (password: string) => {
    await invoke("unlock_session", { password });
    const s = await invoke<SessionStatus>("session_status");
    setSession(s);
  }, []);

  const lockSession = useCallback(async () => {
    try {
      await invoke("lock_session");
    } catch {
      /* 무시 */
    }
    setSession((prev) => ({ ...prev, unlocked: false, remaining_secs: 0 }));
  }, []);

  // 모든 하위 화면 위로 승인 모달과 환영 투어 오버레이를 공통 배치한다.
  const withModal = (node: React.ReactNode) => (
    <ChainProvider value={chain}>
      {/* 투어 오버레이 중 배경 키보드 포커스 차단 */}
      <div inert={showTour ? true : undefined}>{node}</div>
      <AnimatePresence>
        {showTour && (
          <WelcomeTour
            inert={!!pending}
            onDone={() => {
              clearWelcomePending(address);
              setShowTour(false);
              loadReady();
            }}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {pending && !isWindow && (
          <PaymentApprovalModal
            key={pending.id}
            request={pending}
            locked={locked}
            balances={balances}
            accounts={accounts}
            onResolved={() => {
              setPending(null);
              void refreshBalances();
              loadLimits();
              loadHistory();
              notifySync();
            }}
          />
        )}
      </AnimatePresence>
    </ChainProvider>
  );

  if (showBackup) {
    return withModal(
      <BackupFlow
        mode="review"
        onComplete={() => {
          setBackedUp(true);
          setShowBackup(false);
          notifySync();
        }}
        onExit={() => setShowBackup(false)}
      />
    );
  }

  if (showSettings) {
    return withModal(
      <SettingsScreen
        current={settings}
        spend={spend}
        update={update}
        onClose={() => {
          setShowSettings(false);
          loadLimits();
          notifySync();
        }}
      />,
    );
  }

  if (showHistory) {
    return withModal(
      <HistoryScreen
        entries={history}
        onMore={
          history && history.length >= historyLimit
            ? () => setHistoryPage(historyLimit + HISTORY_PAGE)
            : undefined
        }
        onClose={() => setShowHistory(false)}
      />,
    );
  }

  if (showHelp) {
    return withModal(<HelpScreen onClose={() => setShowHelp(false)} />);
  }

  if (showConnect) {
    return withModal(
      <ConnectScreen
        agent={agent}
        ready={ready}
        onClose={() => {
          setShowConnect(false);
          loadReady();
        }}
      />,
    );
  }

  return withModal(
    <main className={shell}>
      <div className="w-full max-w-md flex flex-col gap-4">
        <header className="flex items-center justify-between text-[12px]">
          <button
            type="button"
            onClick={() => setShowAccounts(true)}
            aria-label={t("계정 바꾸기", "Switch account")}
            className={cn(
              // 긴 계정 이름이 헤더 우측 아이콘을 밀어내지 않도록 min-w-0 으로 말줄임을 허용한다.
              "group flex min-w-0 items-center gap-2 -ml-1.5 pl-1.5 pr-2 py-1 rounded-full",
              "text-[var(--color-ink-900)] dark:text-[#E8E5DD] font-medium tracking-tight",
              "hover:bg-[var(--color-ivory-300)] dark:hover:bg-white/5",
              "transition-colors duration-[var(--duration-base)]",
            )}
          >
            <span className="inline-block w-1.5 h-1.5 rounded-full bg-[var(--color-accent)]" aria-hidden />
            <span className="truncate">{accountName(account)}</span>
            <ChevronDown
              size={12}
              className="shrink-0 text-[var(--color-ink-300)] group-hover:text-[var(--color-ink-700)] transition-colors"
            />
          </button>
          <div className="flex shrink-0 items-center gap-1.5">
            <span
              className={cn(
                "mr-1 tracking-tight",
                chain.testnet ? "text-[var(--color-ink-500)]" : "text-[var(--color-accent)] font-medium",
              )}
            >
              {chain.name}
            </span>
            <HeaderIconButton onClick={unlessSending(() => setShowHelp(true))} label={t("도움말", "Help")}>
              <HelpCircle size={14} />
            </HeaderIconButton>
            <HeaderIconButton
              onClick={toggleLock}
              label={
                locked
                  ? t("긴급 잠금 해제", "Turn off emergency lock")
                  : t("긴급 잠금 (모든 송금 차단)", "Emergency lock (blocks every payment)")
              }
              tone={locked ? "danger" : "default"}
            >
              {locked ? <ShieldAlert size={14} /> : <ShieldCheck size={14} />}
            </HeaderIconButton>
            <HeaderIconButton
              onClick={unlessSending(() => {
                setHistoryPage(HISTORY_PAGE);
                setShowHistory(true);
              })}
              label={t("거래 내역", "History")}
            >
              <History size={14} />
            </HeaderIconButton>
            <HeaderIconButton
              onClick={unlessSending(() => setShowBackup(true))}
              label={t("시드 백업", "Back up your words")}
              tone={backedUp ? "default" : "warn"}
            >
              <KeyRound size={14} />
            </HeaderIconButton>
            <HeaderIconButton onClick={unlessSending(() => setShowSettings(true))} label={t("설정", "Settings")}>
              <SettingsIcon size={14} />
            </HeaderIconButton>
            {!isWindow && (
              <HeaderIconButton
                onClick={() => invoke("open_app_window").catch(() => {})}
                label={t("창으로 열기", "Open in window")}
              >
                <Maximize2 size={13} />
              </HeaderIconButton>
            )}
          </div>
        </header>

        <div className="flex">
          <AgentBadge
            connected={agent.connected}
            ready={ready}
            client={agent.client}
            onClick={unlessSending(() => setShowConnect(true))}
          />
        </div>

        {isWindow && pending && <ApprovalElsewhereBanner />}
        {locked && <LockBanner onUnlock={toggleLock} />}
        {!locked && (Number(session.auto_limit) > 0 || session.unlocked) && (
          <SessionBar
            session={session}
            onUnlock={() => setShowUnlock(true)}
            onLock={lockSession}
          />
        )}
        {!backedUp && <BackupNag onBackup={unlessSending(() => setShowBackup(true))} />}
        {isLegacyArcChain(settings?.chain_id) && (
          <LegacyArcBanner onOpenSettings={unlessSending(() => setShowSettings(true))} />
        )}
        {settingsBroken && <SettingsBrokenBanner />}
        {update.info && !update.bannerHidden && (
          <UpdateBanner
            version={update.info.version}
            onOpen={unlessSending(() => {
              update.hideBanner();
              setShowSettings(true);
            })}
            onHide={update.hideBanner}
          />
        )}
      </div>

      <div className="w-full max-w-md">
        <AnimatePresence mode="wait">
          {mode === "balance" && (
            <BalanceCard
              key="balance"
              address={address}
              copied={copied}
              onCopy={() => copy(address)}
              balances={balances}
              balanceError={balanceError}
              refreshing={refreshing}
              onRefresh={refreshBalances}
            />
          )}
          {mode === "receive" && (
            <ReceiveCard key="receive" address={address} onClose={() => setMode("balance")} />
          )}
          {mode === "send" && (
            <SendCard
              key="send"
              usdcBalance={balances?.usdc}
              ethBalance={balances?.eth}
              settings={settings}
              spend={spend}
              account={active}
              onBusy={onSendBusy}
              onClose={closeSend}
              onSent={() => {
                setMode("balance");
                void refreshBalances();
                loadLimits();
                loadHistory();
                notifySync();
              }}
            />
          )}
        </AnimatePresence>
      </div>

      <div className="w-full max-w-md grid grid-cols-2 gap-3">
        <ActionButton
          icon={<ArrowDownLeft size={16} />}
          label={t("받기", "Receive")}
          onClick={() => setMode(mode === "receive" ? "balance" : "receive")}
          active={mode === "receive"}
          disabled={sending}
        />
        <ActionButton
          icon={<ArrowUpRight size={16} />}
          label={t("보내기", "Send")}
          onClick={() => setMode(mode === "send" ? "balance" : "send")}
          active={mode === "send"}
          disabled={locked || sending}
        />
      </div>

      <AnimatePresence>
        {showUnlock && (
          <UnlockSessionModal
            autoLimit={session.auto_limit}
            onUnlock={unlockSession}
            onClose={() => setShowUnlock(false)}
          />
        )}
      </AnimatePresence>

      <AnimatePresence>
        {showAccounts && (
          <AccountSheet
            accounts={accounts}
            active={active}
            onChange={(st) => {
              onAccountsChange(st);
              notifySync();
            }}
            onClose={() => setShowAccounts(false)}
          />
        )}
      </AnimatePresence>
    </main>
  );
}
