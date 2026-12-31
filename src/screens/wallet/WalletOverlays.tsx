// 지갑 화면 공통 오버레이 호스트 — 홈 모달·세션 해제·계정 시트·환영 투어·이탈 확인·결제 승인 모달.

import { AnimatePresence } from "framer-motion";
import { AccountSheet } from "@/components/AccountSheet";
import { PaymentApprovalModal } from "@/components/PaymentApprovalModal";
import { UnlockSessionModal } from "@/components/SessionBar";
import { VaultSheet } from "@/components/vault/VaultSheet";
import { WorkerSheets } from "@/components/worker/WorkerSheets";
import type { AppTab } from "@/components/WindowShell";
import { WelcomeTour } from "@/screens/WelcomeTour";
import type { Account, Balances, PaymentRequest, SessionStatus, Settings, SpendView, WalletStatus } from "@/lib/types";
import { HomeModals, type RemoveTokenTarget } from "./HomeActionModal";
import { UnsavedLeaveDialog } from "./UnsavedLeaveDialog";
import type { HomeCommandController } from "./useHomeCommand";
import type { VaultController } from "./useVaultController";
import type { WorkerController } from "./useWorker";

export function WalletOverlays({
  actionMode,
  addTokenOpen,
  removeToken,
  showUnlock,
  showAccounts,
  showTour,
  approvalOpen,
  leaveTo,
  sending,
  receivingAddress,
  address,
  activeAccount,
  accounts,
  accountsVerified,
  balances,
  settings,
  spend,
  session,
  pending,
  approvalKey,
  reviewChanged,
  simulationBlocked,
  spendRecovered,
  locked,
  blocked,
  onSealBlocked,
  onVerified,
  onSendBusy,
  onCloseAction,
  onCloseAddToken,
  onCloseRemoveToken,
  onSent,
  onTokensChanged,
  onUnlockSession,
  onCloseUnlock,
  onCloseAccounts,
  onDoneTour,
  onCancelLeave,
  onDiscardLeave,
  onHoldUnknown,
  onResolveApproval,
  vault,
  onVaultCreated,
  command,
  worker,
  chainId,
}: {
  actionMode: "receive" | "send" | null;
  addTokenOpen: boolean;
  removeToken: RemoveTokenTarget | null;
  showUnlock: boolean;
  showAccounts: boolean;
  showTour: boolean;
  approvalOpen: boolean;
  leaveTo: AppTab | null;
  sending: boolean;
  receivingAddress: string | null;
  address: string;
  activeAccount: number;
  accounts: Account[];
  accountsVerified: boolean;
  balances: Balances | null;
  settings: Settings | null;
  spend: SpendView | null;
  session: SessionStatus;
  pending: PaymentRequest | null;
  approvalKey: string;
  reviewChanged: boolean;
  simulationBlocked: boolean;
  spendRecovered: boolean;
  locked: boolean;
  blocked: boolean;
  onSealBlocked: () => void;
  onVerified: (status: WalletStatus) => void;
  onSendBusy: (busy: boolean) => void;
  onCloseAction: () => void;
  onCloseAddToken: () => void;
  onCloseRemoveToken: () => void;
  onSent: () => void;
  onTokensChanged: () => Promise<void>;
  onUnlockSession: (password: string) => Promise<void>;
  onCloseUnlock: () => void;
  onCloseAccounts: () => void;
  onDoneTour: () => void;
  onCancelLeave: () => void;
  onDiscardLeave: (target: AppTab) => void;
  onHoldUnknown: () => void;
  onResolveApproval: () => void;
  vault: VaultController;
  onVaultCreated?: () => void;
  command: HomeCommandController;
  worker: WorkerController;
  chainId: number;
}) {
  return (
    <>
      <div inert={approvalOpen ? true : undefined}>
        <HomeModals
          actionMode={actionMode}
          addTokenOpen={addTokenOpen}
          removeToken={removeToken}
          sending={sending}
          receivingAddress={receivingAddress}
          address={address}
          activeAccount={activeAccount}
          accountsVerified={accountsVerified}
          balances={balances}
          settings={settings}
          spend={spend}
          locked={locked || blocked}
          onSealBlocked={onSealBlocked}
          onVerified={onVerified}
          onSendBusy={onSendBusy}
          onCloseAction={onCloseAction}
          onCloseAddToken={onCloseAddToken}
          onCloseRemoveToken={onCloseRemoveToken}
          onSent={onSent}
          onTokensChanged={onTokensChanged}
          sendPrefill={command.prefill}
          sendKey={command.sendKey}
        />
        <WorkerSheets command={command} worker={worker} chainId={chainId} />
        <AnimatePresence>
          {showUnlock && (
            <UnlockSessionModal
              session={session}
              onUnlock={onUnlockSession}
              onClose={onCloseUnlock}
            />
          )}
        </AnimatePresence>
        <AnimatePresence>
          {vault.sheetOpen && (
            <VaultSheet
              entry={vault.sheetEntry}
              state={vault.state}
              refreshing={vault.refreshing}
              activeAccount={activeAccount}
              activeAddress={address}
              accounts={accounts}
              accountsVerified={accountsVerified}
              walletUsdc={balances?.usdc}
              locked={locked}
              blocked={blocked}
              onRefresh={vault.refresh}
              onApplyStatus={vault.applyStatus}
              onActionDone={(res) => {
                vault.onActionDone(res);
                if (res?.actionKind === "create_vault") onVaultCreated?.();
              }}
              onWalletUpdated={onVerified}
              onSealBlocked={onSealBlocked}
              onBusyChange={onSendBusy}
              onClose={vault.closeSheet}
            />
          )}
        </AnimatePresence>
        <AnimatePresence>
          {showAccounts && (
            <AccountSheet
              accounts={accounts}
              accountsVerified={accountsVerified}
              active={activeAccount}
              onChange={onVerified}
              onClose={onCloseAccounts}
            />
          )}
        </AnimatePresence>
        <AnimatePresence>
          {showTour && (
            <WelcomeTour inert={approvalOpen} onDone={onDoneTour} />
          )}
        </AnimatePresence>
        <UnsavedLeaveDialog
          leaveTo={leaveTo}
          onCancel={onCancelLeave}
          onDiscard={onDiscardLeave}
        />
      </div>
      {approvalOpen && pending && (
        <PaymentApprovalModal
          key={approvalKey}
          reviewChanged={reviewChanged}
          simulationBlocked={simulationBlocked}
          spendRecovered={spendRecovered}
          onSealBlocked={onSealBlocked}
          onHoldUnknown={onHoldUnknown}
          request={pending}
          locked={locked}
          balances={balances}
          accounts={accounts}
          activeAccount={activeAccount}
          activeAddress={address}
          onResolved={onResolveApproval}
        />
      )}
    </>
  );
}
