// 팝오버(420px) 전용 홈 뷰 — 기존 카드 중심 레이아웃을 그대로 유지한다.

import { AnimatePresence, motion } from "framer-motion";
import { ArrowDownLeft, ArrowUpRight } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ProjectView } from "@/lib/agentTypes";
import type { ChainConfig } from "@/lib/chain";
import type {
  Account,
  AgentStatus,
  Balances,
  PaymentRequest,
  SessionStatus,
  Settings,
  SpendView,
  TokenBalance,
  WalletStatus,
} from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import type { VaultLoadState, VaultSheetEntry } from "@/lib/vaultTypes";
import { t } from "@/lib/i18n";
import { ActionButton, cardBase, enter, shell } from "@/components/ui";
import { BalanceCard } from "@/components/BalanceCard";
import { DailyLimitGauge } from "@/components/DailyLimitGauge";
import { ReceiveCard } from "@/components/ReceiveCard";
import { SealBanner } from "@/components/SealDialogs";
import { SendCard } from "@/components/SendCard";
import { VaultHomeSummary } from "@/components/vault/VaultHomeSummary";
import { MigrationNotice } from "@/components/WalletPasswordAction";
import { WalletHeader } from "./WalletHeader";

export function PopoverHome({
  mode,
  setMode,
  account,
  address,
  receivingAddress,
  activeAccount,
  accountsVerified,
  migrationPending,
  copied,
  onCopyAddress,
  onWalletUpdated,
  chain,
  locked,
  blocked,
  sending,
  backedUp,
  agent,
  ready,
  pending,
  session,
  settings,
  settingsBroken,
  spend,
  project,
  onEndProject,
  projectEndBusy,
  projectEndError,
  balances,
  balanceError,
  refreshing,
  onRefreshBalances,
  onRequestRemoveToken,
  update,
  lockAlert,
  unlessSending,
  onSealBlocked,
  onSendBusy,
  onCloseSend,
  onSent,
  onOpenAccounts,
  onOpenHelp,
  onToggleLock,
  onOpenHistory,
  onOpenBackup,
  onOpenSettings,
  onOpenConnect,
  onOpenUnlock,
  onLockSession,
  vaultState,
  onOpenVault,
}: {
  mode: "balance" | "receive" | "send";
  setMode: (m: "balance" | "receive" | "send") => void;
  account: Account;
  address: string;
  receivingAddress: string | null;
  activeAccount: number;
  accountsVerified: boolean;
  migrationPending?: boolean;
  copied: boolean;
  onCopyAddress: () => void;
  onWalletUpdated: (next: WalletStatus) => void;
  chain: ChainConfig;
  locked: boolean;
  blocked: boolean;
  sending: boolean;
  backedUp: boolean;
  agent: AgentStatus;
  ready: boolean | null;
  pending: PaymentRequest | null;
  session: SessionStatus;
  settings: Settings | null;
  settingsBroken: boolean;
  spend: SpendView | null;
  project: ProjectView | null;
  onEndProject: () => void;
  projectEndBusy: boolean;
  projectEndError: string | null;
  balances: Balances | null;
  balanceError: string | null;
  refreshing: boolean;
  onRefreshBalances: () => void;
  onRequestRemoveToken: (tok: TokenBalance) => void;
  update: UpdateHook;
  lockAlert: React.ReactNode;
  unlessSending: (fn: () => void) => () => void;
  onSealBlocked: () => void;
  onSendBusy: (busy: boolean) => void;
  onCloseSend: () => void;
  onSent: () => void;
  onOpenAccounts: () => void;
  onOpenHelp: () => void;
  onToggleLock: () => void;
  onOpenHistory: () => void;
  onOpenBackup: () => void;
  onOpenSettings: () => void;
  onOpenConnect: () => void;
  onOpenUnlock: () => void;
  onLockSession: () => void;
  vaultState: VaultLoadState;
  onOpenVault: (entry?: VaultSheetEntry) => void;
}) {
  return (
    <main className={shell}>
      <WalletHeader
        account={account}
        chain={chain}
        locked={locked}
        backedUp={backedUp}
        agent={agent}
        ready={ready}
        pending={pending}
        session={session}
        settings={settings}
        settingsBroken={settingsBroken}
        project={project}
        onEndProject={onEndProject}
        projectEndBusy={projectEndBusy}
        projectEndError={projectEndError}
        update={update}
        unlessSending={unlessSending}
        onOpenAccounts={onOpenAccounts}
        onOpenHelp={onOpenHelp}
        onToggleLock={onToggleLock}
        onOpenHistory={onOpenHistory}
        onOpenBackup={onOpenBackup}
        onOpenSettings={onOpenSettings}
        onOpenConnect={onOpenConnect}
        onOpenUnlock={onOpenUnlock}
        onLockSession={onLockSession}
      />
      <SealBanner />
      {lockAlert}
      <div className="w-full max-w-md">
        {migrationPending && <MigrationNotice onComplete={onWalletUpdated} />}
        <AnimatePresence mode="wait">
          {mode === "balance" && (
            <motion.div key="balance" {...enter}>
              <BalanceCard
                address={receivingAddress}
                copied={copied}
                onCopy={onCopyAddress}
                onVerify={sending ? undefined : () => setMode("receive")}
                balances={balances}
                chainId={settings?.chain_id}
                balanceError={balanceError}
                refreshing={refreshing}
                sending={sending}
                onRefresh={onRefreshBalances}
                onRequestRemoveToken={onRequestRemoveToken}
                vaultSlot={
                  <VaultHomeSummary
                    compact
                    state={vaultState}
                    locked={locked}
                    blocked={blocked}
                    sending={sending}
                    onOpen={onOpenVault}
                  />
                }
              />
              <section className={cn(cardBase, "mt-3 px-5 py-4")}>
                <DailyLimitGauge
                  chain={chain}
                  settings={settings}
                  spend={spend}
                  session={session}
                  locked={locked}
                  compact
                />
              </section>
            </motion.div>
          )}
          {mode === "receive" && (
            <ReceiveCard
              key="receive"
              address={receivingAddress}
              activeAccount={activeAccount}
              accountsVerified={accountsVerified}
              onVerified={onWalletUpdated}
              onClose={onCloseSend}
            />
          )}
          {mode === "send" && (
            <SendCard
              key="send"
              usdcBalance={balances?.usdc}
              ethBalance={balances?.eth}
              tokens={balances?.tokens}
              settings={settings}
              spend={spend}
              account={activeAccount}
              address={address}
              locked={locked || blocked}
              onSealBlocked={onSealBlocked}
              onBusy={onSendBusy}
              onClose={onCloseSend}
              onSent={onSent}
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
          disabled={blocked || locked || sending}
        />
      </div>
    </main>
  );
}
