// 지갑 메인 화면 — 큰 창(80px 아이콘 레일 + 스위스 홈/2단 하위 화면 + 받기·보내기 모달)과 팝오버(420px 카드) 전환.

import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence } from "framer-motion";
import type { Account, WalletStatus } from "@/lib/types";
import { ChainProvider } from "@/lib/chain";
import { useCopy } from "@/lib/useCopy";
import { clearWelcomePending, isWelcomePending } from "@/lib/welcome";
import { WindowShell, type AppTab } from "@/components/WindowShell";
import { AccountSheet } from "@/components/AccountSheet";
import { PaymentApprovalModal } from "@/components/PaymentApprovalModal";
import { UnlockSessionModal } from "@/components/SessionBar";
import { SealBanner } from "@/components/SealDialogs";
import { BackupFlow } from "@/screens/BackupFlow";
import { ConnectScreen } from "@/screens/ConnectScreen";
import { HelpScreen } from "@/screens/HelpScreen";
import { HistoryScreen } from "@/screens/HistoryScreen";
import { ServicesScreen } from "@/screens/ServicesScreen";
import { SettingsScreen, type SettingsGroupId } from "@/screens/SettingsScreen";
import { WelcomeTour } from "@/screens/WelcomeTour";
import { HOME_GOLDEN_GRID, WindowHome } from "@/screens/WindowHome";
import { HomeModals } from "@/screens/wallet/HomeActionModal";
import { LockErrorAlert } from "@/screens/wallet/HomeNotices";
import { PopoverHome } from "@/screens/wallet/PopoverHome";
import { UnsavedLeaveDialog } from "@/screens/wallet/UnsavedLeaveDialog";
import { useProjectStatus } from "@/screens/wallet/useProjectStatus";
import { useWalletNav } from "@/screens/wallet/useWalletNav";
import { HISTORY_PAGE, useWalletState } from "@/screens/wallet/useWalletState";
import { isWindow } from "@/lib/win";
import { notifySync, useSync } from "@/lib/sync";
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
  const [showAddToken, setShowAddToken] = useState(false);
  const [showUnlock, setShowUnlock] = useState(false);
  const [settingsModalOpen, setSettingsModalOpen] = useState(false);
  // 환영 투어를 메인 화면 위 오버레이로 띄워 투어 중에도 결제 폴링·하트비트·승인 모달을 유지한다.
  const [showTour, setShowTour] = useState(() => isWelcomePending(address));
  useSync(() => {
    if (!isWelcomePending(address)) setShowTour(false);
  });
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
  const handleSent = useCallback(() => { setMode("balance"); state.onPaid(); }, [state.onPaid]);

  const project = useProjectStatus(state.chain.id, address, isWindow);

  const nav = useWalletNav({
    sendBusy,
    onResetMode: closeSend,
    loadLimits: state.loadLimits,
    loadReady: state.loadReady,
    setHistoryPage: state.setHistoryPage,
  });

  const closeOverlays = useCallback(() => {
    setShowAccounts(false);
    setShowAddToken(false);
    setShowUnlock(false);
  }, []);

  const navigate = useCallback(
    (next: AppTab) => nav.navigate(next, closeOverlays),
    [nav, closeOverlays],
  );
  const openSettings = useCallback(
    (group?: SettingsGroupId) => nav.openSettings(group, closeOverlays),
    [nav, closeOverlays],
  );

  const account: Account =
    accounts.find((a) => a.index === active) ?? { index: active, address, label: "" };

  const seal = useSealContext();
  const blocked = !seal.check || seal.blocked;
  const autopayReady = Number(state.session.auto_limit) > 0 && Number(state.session.auto_daily_limit) > 0;
  const canUnlock = !state.locked && !state.session.unlocked && (!blocked || seal.check?.state === "unverified")
    && (state.session.verification_required === true || autopayReady);
  useEffect(() => { if (!canUnlock) setShowUnlock(false); }, [canUnlock]);
  const approvalOpen = Boolean(state.pending && !isWindow && (state.holding || !blocked) && !seal.dialogOpen);
  const homeActionOpen = isWindow && nav.tab === "home" && mode !== "balance";
  const addTokenOpen = isWindow && nav.tab === "home" && showAddToken && Boolean(receivingAddress) && !blocked;
  const anyModalOpen =
    showTour || showAccounts || (showUnlock && canUnlock) || approvalOpen || Boolean(nav.leaveTo) || homeActionOpen || addTokenOpen;
  useEffect(() => { if (!receivingAddress || blocked) setShowAddToken(false); }, [receivingAddress, blocked]);

  // 모든 하위 화면 위로 모달·투어 오버레이를 공통 배치하고, 열려 있는 동안 배경·하위 모달 포커스를 차단한다.
  const withModal = (node: React.ReactNode) => (
    <ChainProvider value={state.chain}>
      <div inert={anyModalOpen ? true : undefined}>{node}</div>
      <div inert={approvalOpen ? true : undefined}>
        <HomeModals
          actionMode={homeActionOpen && (mode === "receive" || mode === "send") ? mode : null}
          addTokenOpen={addTokenOpen}
          sending={sending}
          receivingAddress={receivingAddress}
          address={address}
          activeAccount={active}
          accountsVerified={accountsVerified}
          balances={state.balances}
          settings={state.settings}
          spend={state.spend}
          locked={state.locked || blocked}
          onSealBlocked={seal.block}
          onVerified={updateWallet}
          onSendBusy={onSendBusy}
          onCloseAction={closeSend}
          onCloseAddToken={() => setShowAddToken(false)}
          onSent={handleSent}
          onTokensChanged={state.refreshBalances}
        />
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
              onDone={() => { clearWelcomePending(address); setShowTour(false); state.loadReady(); notifySync(); }}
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

  const partialHistory =
    state.history && state.history.length >= state.historyLimit ? state.history.length : undefined;
  const loadMoreHistory = partialHistory
    ? () => state.setHistoryPage(state.historyLimit + HISTORY_PAGE)
    : undefined;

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
          project={project.active}
          locked={state.locked}
          onEndProject={project.active ? () => void project.end() : undefined}
          projectEndBusy={project.busy}
          projectEndError={project.error}
          error={state.historyError}
          onRetry={state.retryHistory}
          onMore={loadMoreHistory}
          partial={partialHistory}
          onClose={() => navigate("home")}
        />
      );
    }
    if (nav.tab === "services" && isWindow) {
      return (
        <ServicesScreen
          entries={state.history}
          historyError={state.historyError}
          onRetryHistory={state.retryHistory}
          partial={partialHistory}
          onMore={loadMoreHistory}
        />
      );
    }
    if (nav.tab === "help") return <HelpScreen onClose={() => navigate("home")} />;
    if (nav.tab === "connect") return <ConnectScreen entries={state.history} onClose={() => navigate("home")} />;
    return null;
  };

  const lockAlert = (
    <LockErrorAlert error={state.lockError} onRetry={state.retryLock} onDismiss={state.dismissLockError} />
  );

  if (isWindow) {
    const subContent = renderTabContent();
    const wrapHomeBand = (node: React.ReactNode, sticky = false) => {
      const golden = !subContent && !sidePanel;
      const cls = golden ? `${HOME_GOLDEN_GRID} pt-6` : sticky ? "px-8 pt-6 min-[880px]:px-14" : "px-8 pt-6";
      return (
        <div className={sticky ? `sticky top-0 z-10 bg-bg ${cls}` : cls}>
          <div className={golden ? "col-start-2 min-w-0" : undefined}>{node}</div>
        </div>
      );
    };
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
        {seal.blocked && wrapHomeBand(<SealBanner />)}
        {state.lockError && wrapHomeBand(lockAlert, true)}
        {subContent ?? (
          <WindowHome
            account={account}
            address={receivingAddress}
            migrationPending={status.migration_pending}
            onWalletUpdated={updateWallet}
            balances={state.balances}
            balanceError={state.balanceError}
            refreshing={state.refreshing}
            onRefresh={state.refreshBalances}
            agent={state.agent}
            ready={state.ready}
            pending={blocked ? null : state.pending}
            session={state.session}
            settings={state.settings}
            settingsBroken={state.settingsBroken}
            spend={state.spend}
            project={project.active}
            onEndProject={() => void project.end()}
            projectEndBusy={project.busy}
            projectEndError={project.error}
            locked={state.locked}
            blocked={blocked}
            sending={sending}
            backedUp={state.backedUp}
            update={state.update}
            onAccounts={unlessSending(() => setShowAccounts(true))}
            onNetwork={unlessSending(() => openSettings("network"))}
            onConnect={unlessSending(() => navigate("connect"))}
            onBackup={unlessSending(() => navigate("backup"))}
            onOpenSettings={(g) => unlessSending(() => openSettings(g))()}
            onToggleLock={state.toggleLock}
            onOpenUnlock={() => setShowUnlock(true)}
            onLockSession={state.lockSession}
            onReceive={() => setMode("receive")}
            onSend={() => setMode("send")}
            onAddToken={unlessSending(() => setShowAddToken(true))}
            sidePanel={sidePanel}
          />
        )}
      </WindowShell>,
    );
  }

  const subContent = renderTabContent();
  if (subContent) return withModal(subContent);

  return withModal(
    <PopoverHome
      mode={mode}
      setMode={setMode}
      account={account}
      address={address}
      receivingAddress={receivingAddress}
      activeAccount={active}
      accountsVerified={accountsVerified}
      migrationPending={status.migration_pending}
      copied={copied}
      onCopyAddress={() => { if (receivingAddress) copy(receivingAddress); }}
      onWalletUpdated={updateWallet}
      chain={state.chain}
      locked={state.locked}
      blocked={blocked}
      sending={sending}
      backedUp={state.backedUp}
      agent={state.agent}
      ready={state.ready}
      pending={blocked ? null : state.pending}
      session={state.session}
      settings={state.settings}
      settingsBroken={state.settingsBroken}
      spend={state.spend}
      balances={state.balances}
      balanceError={state.balanceError}
      refreshing={state.refreshing}
      onRefreshBalances={state.refreshBalances}
      update={state.update}
      lockAlert={lockAlert}
      unlessSending={unlessSending}
      onSealBlocked={seal.block}
      onSendBusy={onSendBusy}
      onCloseSend={closeSend}
      onSent={handleSent}
      onOpenAccounts={() => setShowAccounts(true)}
      onOpenHelp={() => navigate("help")}
      onToggleLock={state.toggleLock}
      onOpenHistory={() => navigate("history")}
      onOpenBackup={() => navigate("backup")}
      onOpenSettings={() => navigate("settings")}
      onOpenConnect={() => navigate("connect")}
      onOpenUnlock={() => setShowUnlock(true)}
      onLockSession={state.lockSession}
    />,
  );
}
