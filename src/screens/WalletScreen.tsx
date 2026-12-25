// 지갑 메인 화면 — 잔액·받기·보내기 카드, 큰 창 64px 아이콘 레일 및 하위 화면 전환, 승인 모달·투어 오버레이.

import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence } from "framer-motion";
import { ArrowDownLeft, ArrowUpRight, X } from "lucide-react";
import type { Account, WalletStatus } from "@/lib/types";
import { ChainProvider } from "@/lib/chain";
import { useCopy } from "@/lib/useCopy";
import { clearWelcomePending, isWelcomePending } from "@/lib/welcome";
import { shell, ActionButton } from "@/components/ui";
import { WindowHomeLayout, WindowShell, type AppTab } from "@/components/WindowShell";
import { AccountSheet } from "@/components/AccountSheet";
import { BalanceCard } from "@/components/BalanceCard";
import { ReceiveCard } from "@/components/ReceiveCard";
import { MigrationNotice } from "@/components/WalletPasswordAction";
import { SendCard } from "@/components/SendCard";
import { PaymentApprovalModal } from "@/components/PaymentApprovalModal";
import { UnlockSessionModal } from "@/components/SessionBar";
import { BackupFlow } from "@/screens/BackupFlow";
import { ConnectScreen } from "@/screens/ConnectScreen";
import { HelpScreen } from "@/screens/HelpScreen";
import { HistoryScreen } from "@/screens/HistoryScreen";
import { ServicesScreen } from "@/screens/ServicesScreen";
import { SettingsScreen } from "@/screens/SettingsScreen";
import { WelcomeTour } from "@/screens/WelcomeTour";
import { UnsavedLeaveDialog } from "@/screens/wallet/UnsavedLeaveDialog";
import { WalletHeader } from "@/screens/wallet/WalletHeader";
import { useWalletNav } from "@/screens/wallet/useWalletNav";
import { HISTORY_PAGE, useWalletState } from "@/screens/wallet/useWalletState";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { notifySync } from "@/lib/sync";
import { SealBanner } from "@/components/SealDialogs";
import { useSealContext } from "./wallet/useSeal";

type Mode = "balance" | "receive" | "send";

export function WalletScreen({
  status,
  onAccountsChange,
  sidePanel,
}: {
  status: WalletStatus;
  onAccountsChange: (status: WalletStatus) => void;
  /** 큰 창 홈의 우측 보조 패널(320px) 확장 슬롯. */
  sidePanel?: React.ReactNode;
}) {
  const { accounts, active, backed_up: initialBackedUp } = status;
  const address = status.address!;
  const accountsVerified = status.accounts_verified === true;
  const receivingAddress = accountsVerified ? address : null;
  function updateWallet(next: WalletStatus) {
    onAccountsChange(next);
    notifySync();
  }
  const [mode, setMode] = useState<Mode>("balance");
  const [showAccounts, setShowAccounts] = useState(false);
  const [showUnlock, setShowUnlock] = useState(false);
  const [settingsModalOpen, setSettingsModalOpen] = useState(false);
  // 환영 투어를 메인 화면 위 오버레이로 띄워 투어 중에도 결제 폴링·하트비트·승인 모달을 유지한다.
  const [showTour, setShowTour] = useState(() => isWelcomePending(address));
  const [copied, copy] = useCopy();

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

  const state = useWalletState({
    address: receivingAddress,
    activeAccount: active,
    initialBackedUp,
    sendBusy,
    onResetMode: closeSend,
  });

  const nav = useWalletNav({
    sendBusy,
    onResetMode: closeSend,
    loadLimits: state.loadLimits,
    loadReady: state.loadReady,
    setHistoryPage: state.setHistoryPage,
  });

  const closeOverlays = useCallback(() => {
    setShowAccounts(false);
    setShowUnlock(false);
  }, []);

  const navigate = useCallback(
    (next: AppTab) => nav.navigate(next, closeOverlays),
    [nav, closeOverlays],
  );

  const account: Account =
    accounts.find((a) => a.index === active) ?? { index: active, address, label: "" };

  const seal = useSealContext();
  const blocked = !seal.check || seal.blocked;
  const autopayReady = Number(state.session.auto_limit) > 0 && Number(state.session.auto_daily_limit) > 0;
  const canUnlock = !state.locked && !state.session.unlocked && (!blocked || seal.check?.state === "unverified")
    && (state.session.verification_required === true || autopayReady);
  useEffect(() => {
    if (!canUnlock) setShowUnlock(false);
  }, [canUnlock]);
  const approvalOpen = Boolean(state.pending && !isWindow && (state.holding || !blocked) && !seal.dialogOpen);
  const anyModalOpen = showTour || showAccounts || (showUnlock && canUnlock) || approvalOpen || Boolean(nav.leaveTo);

  // 모든 하위 화면 위로 모달·투어 오버레이를 공통 배치하고, 열려 있는 동안 배경·하위 모달 포커스를 차단한다.
  const withModal = (node: React.ReactNode) => (
    <ChainProvider value={state.chain}>
      <div inert={anyModalOpen ? true : undefined}>{node}</div>
      <div inert={approvalOpen ? true : undefined}>
        <AnimatePresence>
          {showUnlock && canUnlock && (
            <UnlockSessionModal
              session={state.session}
              onUnlock={state.unlockSession}
              onClose={() => setShowUnlock(false)}
            />
          )}
        </AnimatePresence>
        <AnimatePresence>
          {showAccounts && (
            <AccountSheet
              accounts={accounts}
              accountsVerified={accountsVerified}
              active={active}
              onChange={updateWallet}
              onClose={() => setShowAccounts(false)}
            />
          )}
        </AnimatePresence>
        <AnimatePresence>
          {showTour && (
            <WelcomeTour
              inert={approvalOpen}
              onDone={() => {
                clearWelcomePending(address);
                setShowTour(false);
                state.loadReady();
              }}
            />
          )}
        </AnimatePresence>
        <UnsavedLeaveDialog
          leaveTo={nav.leaveTo}
          onCancel={() => nav.setLeaveTo(null)}
          onDiscard={(target) => nav.discardAndLeave(target, closeOverlays)}
        />
      </div>
      {approvalOpen && state.pending && (
        <PaymentApprovalModal
          key={state.approvalKey}
          reviewChanged={state.reviewChanged}
          simulationBlocked={state.simulationBlocked}
          spendRecovered={state.spendRecovered}
          onSealBlocked={seal.block}
          onHoldUnknown={state.holdPending}
          request={state.pending}
          locked={state.locked}
          balances={state.balances}
          accounts={accounts}
          onResolved={() => {
            state.clearPending();
            state.onPaid();
          }}
        />
      )}
    </ChainProvider>
  );

  const renderTabContent = () => {
    if (nav.tab === "backup") {
      return (
        <BackupFlow
          mode="review"
          onComplete={() => { state.setBackedUp(true); nav.setTab("home"); notifySync(); }}
          onExit={() => navigate("home")}
        />
      );
    }
    if (nav.tab === "settings") {
      return (
        <SettingsScreen
          current={state.settings}
          spend={state.spend}
          update={state.update}
          suspended={approvalOpen || seal.dialogOpen}
          initialGroup={nav.settingsGroup}
          onGuard={nav.onSettingsGuard}
          onModalOpenChange={setSettingsModalOpen}
          onSaved={async () => {
            const fresh = await state.reloadSettings();
            state.reloadLimitsMeta();
            notifySync();
            return fresh;
          }}
          onClose={() => navigate("home")}
        />
      );
    }
    if (nav.tab === "history") {
      return (
        <HistoryScreen
          entries={state.history}
          error={state.historyError}
          onRetry={state.retryHistory}
          onMore={
            state.history && state.history.length >= state.historyLimit
              ? () => state.setHistoryPage(state.historyLimit + HISTORY_PAGE)
              : undefined
          }
          onClose={() => navigate("home")}
        />
      );
    }
    if (nav.tab === "services" && isWindow) {
      const partial = state.history && state.history.length >= state.historyLimit ? state.history.length : undefined;
      return (
        <ServicesScreen
          entries={state.history}
          historyError={state.historyError}
          onRetryHistory={state.retryHistory}
          partial={partial}
          onMore={partial ? () => state.setHistoryPage(state.historyLimit + HISTORY_PAGE) : undefined}
        />
      );
    }
    if (nav.tab === "help") return <HelpScreen onClose={() => navigate("home")} />;
    if (nav.tab === "connect") return <ConnectScreen onClose={() => navigate("home")} />;
    return null;
  };

  const lockAlert = state.lockError && (
    <div
      role="alert"
      className="flex w-full max-w-md win:max-w-[600px] items-center gap-3 rounded-[var(--radius-card)] bg-danger-tint px-4 py-3 text-sm text-danger"
    >
      <p className="min-w-0 flex-1 break-words">{state.lockError}</p>
      <button type="button" onClick={state.retryLock} className="shrink-0 font-medium underline">
        {t("다시 시도", "Retry")}
      </button>
      <button type="button" onClick={state.dismissLockError} aria-label={t("잠금 오류 닫기", "Dismiss lock error")} className="shrink-0 p-1 hover:text-danger-hover">
        <X size={14} />
      </button>
    </div>
  );

  const homeHeader = (
    <WalletHeader
      account={account}
      chain={state.chain}
      locked={state.locked}
      backedUp={state.backedUp}
      agent={state.agent}
      ready={state.ready}
      pending={blocked ? null : state.pending}
      session={state.session}
      settings={state.settings}
      settingsBroken={state.settingsBroken}
      update={state.update}
      unlessSending={unlessSending}
      onOpenAccounts={() => setShowAccounts(true)}
      onOpenHelp={() => navigate("help")}
      onToggleLock={state.toggleLock}
      onOpenHistory={() => navigate("history")}
      onOpenBackup={() => navigate("backup")}
      onOpenSettings={() => navigate("settings")}
      onOpenConnect={() => navigate("connect")}
      onOpenUnlock={() => setShowUnlock(true)}
      onLockSession={state.lockSession}
    />
  );

  const homeMain = (
    <div className={isWindow ? "w-full" : "w-full max-w-md"}>
      {status.migration_pending && <MigrationNotice onComplete={updateWallet} />}
      <AnimatePresence mode="wait">
        {mode === "balance" && (
          <BalanceCard
            key="balance"
            address={receivingAddress}
            copied={copied}
            onCopy={() => { if (receivingAddress) copy(receivingAddress); }}
            onVerify={sending ? undefined : () => setMode("receive")}
            balances={state.balances}
            chainId={state.settings?.chain_id}
            balanceError={state.balanceError}
            refreshing={state.refreshing}
            onRefresh={state.refreshBalances}
          />
        )}
        {mode === "receive" && (
          <ReceiveCard
            key="receive"
            address={receivingAddress}
            activeAccount={active}
            accountsVerified={accountsVerified}
            onVerified={updateWallet}
            onClose={closeSend}
          />
        )}
        {mode === "send" && (
          <SendCard
            key="send"
            usdcBalance={state.balances?.usdc}
            ethBalance={state.balances?.eth}
            settings={state.settings}
            spend={state.spend}
            account={active}
            address={address}
            locked={state.locked || blocked}
            onSealBlocked={seal.block}
            onBusy={onSendBusy}
            onClose={closeSend}
            onSent={() => {
              setMode("balance");
              state.onPaid();
            }}
          />
        )}
      </AnimatePresence>
    </div>
  );

  const homeActions = (
    <div className={isWindow ? "w-full grid grid-cols-2 gap-3" : "w-full max-w-md grid grid-cols-2 gap-3"}>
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
        disabled={blocked || state.locked || sending}
      />
    </div>
  );

  if (isWindow) {
    const subContent = renderTabContent();
    return withModal(
      <WindowShell
        activeTab={nav.tab}
        locked={state.locked}
        backedUp={state.backedUp}
        agentConnected={state.agent.connected}
        hasUpdate={Boolean(state.update.info && !state.update.bannerHidden)}
        sending={sending || nav.settingsBusy}
        railInert={settingsModalOpen}
        onSelectTab={navigate}
        onToggleLock={state.toggleLock}
      >
        {seal.blocked && <div className="px-5 pt-14"><SealBanner /></div>}
        {lockAlert && (
          <div className="sticky top-0 z-10 flex justify-center bg-bg px-5 pt-14 min-[640px]:px-10">
            {lockAlert}
          </div>
        )}
        {subContent ?? (
          <WindowHomeLayout sidePanel={sidePanel}>
            {homeHeader}
            {homeMain}
            {homeActions}
          </WindowHomeLayout>
        )}
      </WindowShell>,
    );
  }

  const subContent = renderTabContent();
  if (subContent) return withModal(subContent);

  return withModal(
    <main className={shell}>
      {homeHeader}
      <SealBanner />
      {lockAlert}
      {homeMain}
      {homeActions}
    </main>,
  );
}
