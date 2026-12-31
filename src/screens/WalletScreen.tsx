// 지갑 메인 화면 — 큰 창(80px 아이콘 레일 + 스위스 홈/2단 하위 화면 + 받기·보내기 모달)과 팝오버(420px 카드) 전환.

import { useCallback, useEffect, useState } from "react";
import type { Account, WalletStatus } from "@/lib/types";
import { isAutopayActive } from "@/lib/autopay";
import { ChainProvider } from "@/lib/chain";
import { useCopy } from "@/lib/useCopy";
import { clearWelcomePending, isWelcomePending } from "@/lib/welcome";
import { WindowShell, type AppTab } from "@/components/WindowShell";
import { SealBanner } from "@/components/SealDialogs";
import { HomeCommandPanel } from "@/components/worker/HomeCommandPanel";
import { BackupFlow } from "@/screens/BackupFlow";
import { ConnectScreen } from "@/screens/ConnectScreen";
import { HelpScreen } from "@/screens/HelpScreen";
import { HistoryScreen } from "@/screens/HistoryScreen";
import { ServicesScreen } from "@/screens/ServicesScreen";
import { SettingsScreen, type SettingsGroupId } from "@/screens/SettingsScreen";
import { VaultScreen } from "@/screens/VaultScreen";
import { HOME_PAD_X, WindowHome } from "@/screens/WindowHome";
import { LockErrorAlert } from "@/screens/wallet/HomeNotices";
import { PopoverHome } from "@/screens/wallet/PopoverHome";
import { WalletOverlays } from "@/screens/wallet/WalletOverlays";
import { useHomeCommand } from "@/screens/wallet/useHomeCommand";
import { useProjectStatus } from "@/screens/wallet/useProjectStatus";
import { useSendGuard } from "@/screens/wallet/useSendGuard";
import { useTokenModals } from "@/screens/wallet/useTokenModals";
import { useVaultController } from "@/screens/wallet/useVaultController";
import { useWalletNav } from "@/screens/wallet/useWalletNav";
import { HISTORY_PAGE, useWalletState } from "@/screens/wallet/useWalletState";
import { useWorker } from "@/screens/wallet/useWorker";
import { isWindow } from "@/lib/win";
import { notifySync, useSync } from "@/lib/sync";
import { useSealContext } from "./wallet/useSeal";

type Mode = "balance" | "receive" | "send";

export function WalletScreen({
  status,
  onAccountsChange,
}: {
  status: WalletStatus;
  onAccountsChange: (status: WalletStatus) => void;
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
  const [childModalOpen, setChildModalOpen] = useState(false);
  // 환영 투어를 메인 화면 위 오버레이로 띄워 투어 중에도 결제 폴링·하트비트·승인 모달을 유지한다.
  const [showTour, setShowTour] = useState(() => isWelcomePending(address));
  useSync(() => {
    if (!isWelcomePending(address)) setShowTour(false);
  });
  const [copied, copy] = useCopy();

  const { sendBusy, sending, onSendBusy, unlessSending } = useSendGuard();
  const closeSend = useCallback(() => setMode("balance"), []);

  const state = useWalletState({
    address: receivingAddress,
    activeAccount: active,
    initialBackedUp,
    sendBusy,
    onResetMode: closeSend,
  });
  const handleSent = useCallback(() => { setMode("balance"); state.onPaid(); }, [state.onPaid]);

  const project = useProjectStatus(state.chain.id, address, true);

  const nav = useWalletNav({
    sendBusy,
    onResetMode: closeSend,
    loadLimits: state.loadLimits,
    loadReady: state.loadReady,
    setHistoryPage: state.setHistoryPage,
  });

  const seal = useSealContext();
  const blocked = !seal.check || seal.blocked;
  const vault = useVaultController({
    chainId: state.settings?.chain_id,
    rpcUrl: state.settings?.rpc_url,
    activeAccount: active,
    enabled: !blocked,
    sendBusy,
    onSealBlocked: seal.block,
    onMutated: state.onPaid,
  });

  const { showAddToken, setShowAddToken, removeToken, setRemoveToken, requestRemoveToken } =
    useTokenModals({ chainId: state.chain.id, usable: Boolean(receivingAddress) && !blocked, sendBusy });

  const closeOverlays = useCallback(() => {
    setShowAccounts(false);
    setShowAddToken(false);
    setRemoveToken(null);
    setShowUnlock(false);
    vault.closeSheet();
  }, [vault.closeSheet, setShowAddToken, setRemoveToken]);

  const navigate = useCallback(
    (next: AppTab) => nav.navigate(next, closeOverlays),
    [nav, closeOverlays],
  );
  const openSettings = useCallback(
    (group?: SettingsGroupId) => nav.openSettings(group, closeOverlays),
    [nav, closeOverlays],
  );
  const openHelp = useCallback(
    (topic?: string) => nav.openHelp(topic, closeOverlays),
    [nav, closeOverlays],
  );

  const account: Account =
    accounts.find((a) => a.index === active) ?? { index: active, address, label: "" };

  const autopayReady = isAutopayActive(state.session.auto_limit, state.session.auto_daily_limit);
  const canUnlock = !state.locked && !state.session.unlocked && (!blocked || seal.check?.state === "unverified")
    && (state.session.verification_required === true || autopayReady);
  useEffect(() => { if (!canUnlock) setShowUnlock(false); }, [canUnlock]);
  const approvalOpen = Boolean(state.pending && !isWindow && (state.holding || !blocked) && !seal.dialogOpen);
  const homeActionOpen = isWindow && nav.tab === "home" && mode !== "balance";
  const addTokenOpen = isWindow && nav.tab === "home" && showAddToken && Boolean(receivingAddress) && !blocked;
  const worker = useWorker({
    enabled: isWindow && nav.tab === "home", chainId: state.chain.id, sessionUnlocked: state.session.unlocked, seal,
  });
  const baseModalOpen =
    showTour || showAccounts || vault.sheetOpen || (showUnlock && canUnlock) || approvalOpen ||
    Boolean(nav.leaveTo) || homeActionOpen || addTokenOpen || Boolean(removeToken);
  const command = useHomeCommand({
    blocked: baseModalOpen || childModalOpen || sending || seal.dialogOpen, sendOpen: mode === "send", onHome: () => navigate("home"),
  });
  const anyModalOpen = baseModalOpen || command.sheet !== null;

  // 모든 하위 화면 위로 모달·투어 오버레이를 공통 배치하고, 열려 있는 동안 배경·하위 모달 포커스를 차단한다.
  const withModal = (node: React.ReactNode) => (
    <ChainProvider value={state.chain}>
      <div inert={anyModalOpen ? true : undefined}>{node}</div>
        <WalletOverlays
        actionMode={homeActionOpen && (mode === "receive" || mode === "send") ? mode : null}
        addTokenOpen={addTokenOpen} removeToken={removeToken} showUnlock={showUnlock && canUnlock}
        showAccounts={showAccounts} showTour={showTour} approvalOpen={approvalOpen} leaveTo={nav.leaveTo}
        sending={sending} receivingAddress={receivingAddress} address={address} activeAccount={active}
        accounts={accounts} accountsVerified={accountsVerified} balances={state.balances}
        settings={state.settings} spend={state.spend} session={state.session} pending={state.pending}
        approvalKey={state.approvalKey} reviewChanged={state.reviewChanged}
        simulationBlocked={state.simulationBlocked} spendRecovered={state.spendRecovered}
        locked={state.locked} blocked={blocked} onSealBlocked={seal.block} onVerified={updateWallet}
        onSendBusy={onSendBusy} onCloseAction={closeSend} onCloseAddToken={() => setShowAddToken(false)}
        onCloseRemoveToken={() => setRemoveToken(null)} onSent={handleSent}
        onTokensChanged={state.refreshBalances} onUnlockSession={state.unlockSession}
        onCloseUnlock={() => setShowUnlock(false)} onCloseAccounts={() => setShowAccounts(false)}
        onDoneTour={() => { clearWelcomePending(address); setShowTour(false); state.loadReady(); notifySync(); }}
        onCancelLeave={() => nav.setLeaveTo(null)}
        onDiscardLeave={(target) => nav.discardAndLeave(target, closeOverlays)}
        onHoldUnknown={state.holdPending}
        onResolveApproval={() => { state.clearPending(); state.onPaid(); }}
        command={command} worker={worker} chainId={state.chain.id}
        vault={vault} onVaultCreated={isWindow ? () => navigate("vault") : undefined}
      />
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
          onComplete={() => { state.setBackedUp(true); navigate("home"); notifySync(); }}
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
          onModalOpenChange={setChildModalOpen}
          onSaved={async () => {
            const fresh = await state.reloadSettings();
            state.reloadLimitsMeta();
            void state.reloadSession();
            notifySync();
            return fresh;
          }}
          vaultState={vault.state}
          onOpenVault={() => (isWindow ? navigate("vault") : vault.openSheet("overview"))}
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
    if (nav.tab === "services" && isWindow) return <ServicesScreen onModalOpenChange={setChildModalOpen} />;
    if (nav.tab === "vault" && isWindow) {
      return (
        <VaultScreen
          vault={vault} account={account} accounts={accounts} accountsVerified={accountsVerified}
          walletUsdc={state.balances?.usdc} locked={state.locked} blocked={blocked} sending={sending}
          hasTopBanner={seal.blocked || Boolean(state.lockError)} history={state.history}
          historyError={state.historyError} onRetryHistory={state.retryHistory}
          onOpenHistory={unlessSending(() => navigate("history"))}
          onAccounts={unlessSending(() => setShowAccounts(true))}
          onNetwork={unlessSending(() => openSettings("network"))}
          onWalletUpdated={updateWallet} onSealBlocked={seal.block} onBusyChange={onSendBusy}
          onOpenHelp={unlessSending(() => openHelp("vault"))}
        />
      );
    }
    if (nav.tab === "help") return <HelpScreen initialTopic={nav.helpTopic} onClose={() => navigate("home")} />;
    if (nav.tab === "connect") {
      return <ConnectScreen entries={state.history} onOpenHelp={unlessSending(() => openHelp("connect"))} onClose={() => navigate("home")} />;
    }
    return null;
  };

  const lockAlert = (
    <LockErrorAlert error={state.lockError} onRetry={state.retryLock} onDismiss={state.dismissLockError} />
  );

  if (isWindow) {
    const subContent = renderTabContent();
    const hasTopBanner = seal.blocked || Boolean(state.lockError);
    const wrapHomeBand = (node: React.ReactNode, sticky = false) => (
      <div
        inert={childModalOpen ? true : undefined}
        className={sticky ? `sticky top-0 z-10 bg-bg ${HOME_PAD_X} pt-6` : `${HOME_PAD_X} pt-6`}
      >
        {node}
      </div>
    );
    return withModal(
      <WindowShell
        activeTab={nav.tab}
        locked={state.locked}
        backedUp={state.backedUp}
        agentConnected={state.agent.connected}
        vaultDot={vault.dot}
        hasUpdate={Boolean(state.update.info && !state.update.bannerHidden)}
        sending={sending || nav.settingsBusy}
        railInert={childModalOpen}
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
            onRefresh={() => { void state.refreshBalances(); vault.refresh(); }}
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
            onOpenUnlock={unlessSending(() => setShowUnlock(true))}
            onLockSession={state.lockSession}
            onReceive={() => setMode("receive")}
            onSend={() => { command.setPrefill(null); setMode("send"); }}
            onAddToken={unlessSending(() => setShowAddToken(true))}
            onRequestRemoveToken={requestRemoveToken}
            hasTopBanner={hasTopBanner}
            history={state.history}
            historyError={state.historyError}
            onRetryHistory={state.retryHistory}
            onOpenHistory={unlessSending(() => navigate("history"))}
            vaultState={vault.state}
            onOpenVault={(entry) => (entry === "pull" ? vault.openSheet("pull") : navigate("vault"))}
            commandPanel={
              <HomeCommandPanel
                {...{ command, worker, wallet: state, vault, blocked, sending, canUnlock }}
                onSend={() => setMode("send")} onOpenUnlock={unlessSending(() => setShowUnlock(true))}
              />
            }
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
      project={project.active}
      onEndProject={() => void project.end()}
      projectEndBusy={project.busy}
      projectEndError={project.error}
      balances={state.balances}
      balanceError={state.balanceError}
      refreshing={state.refreshing}
      onRefreshBalances={() => { void state.refreshBalances(); vault.refresh(); }}
      onRequestRemoveToken={requestRemoveToken}
      update={state.update}
      lockAlert={lockAlert}
      unlessSending={unlessSending}
      onSealBlocked={seal.block}
      onSendBusy={onSendBusy}
      onCloseSend={closeSend}
      onSent={handleSent}
      onOpenAccounts={unlessSending(() => setShowAccounts(true))}
      onOpenHelp={() => navigate("help")}
      onToggleLock={state.toggleLock}
      onOpenHistory={() => navigate("history")}
      onOpenBackup={() => navigate("backup")}
      onOpenSettings={() => navigate("settings")}
      onOpenConnect={() => navigate("connect")}
      onOpenUnlock={unlessSending(() => setShowUnlock(true))}
      onLockSession={state.lockSession}
      vaultState={vault.state}
      onOpenVault={vault.openSheet}
    />,
  );
}
