// 큰 창 홈의 모달 호스트(받기 · 보내기 · 토큰 추가) — 기존 ReceiveCard·SendCard·AddTokenSheet 안전 가드를 유지한다.

import { AnimatePresence, motion } from "framer-motion";
import { AddTokenSheet } from "@/components/AddTokenSheet";
import { ReceiveCard } from "@/components/ReceiveCard";
import { SendCard } from "@/components/SendCard";
import { modalOverlay, useDialogFocus } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { Balances, Settings, SpendView, WalletStatus } from "@/lib/types";

export function HomeModals({
  actionMode,
  addTokenOpen,
  sending,
  receivingAddress,
  address,
  activeAccount,
  accountsVerified,
  balances,
  settings,
  spend,
  locked,
  onSealBlocked,
  onVerified,
  onSendBusy,
  onCloseAction,
  onCloseAddToken,
  onSent,
  onTokensChanged,
}: {
  actionMode: "receive" | "send" | null;
  addTokenOpen: boolean;
  sending: boolean;
  receivingAddress: string | null;
  address: string;
  activeAccount: number;
  accountsVerified: boolean;
  balances: Balances | null;
  settings: Settings | null;
  spend: SpendView | null;
  locked: boolean;
  onSealBlocked: () => void;
  onVerified: (status: WalletStatus) => void;
  onSendBusy: (busy: boolean) => void;
  onCloseAction: () => void;
  onCloseAddToken: () => void;
  onSent: () => void;
  onTokensChanged: () => Promise<void>;
}) {
  return (
    <>
      <AnimatePresence>
        {actionMode && (
          <HomeActionModal
            mode={actionMode}
            sending={sending}
            receivingAddress={receivingAddress}
            address={address}
            activeAccount={activeAccount}
            accountsVerified={accountsVerified}
            balances={balances}
            settings={settings}
            spend={spend}
            locked={locked}
            onSealBlocked={onSealBlocked}
            onVerified={onVerified}
            onSendBusy={onSendBusy}
            onClose={onCloseAction}
            onSent={onSent}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {addTokenOpen && (
          <AddTokenSheet
            tokens={balances?.tokens ?? []}
            onChanged={onTokensChanged}
            onSealBlocked={onSealBlocked}
            onClose={onCloseAddToken}
          />
        )}
      </AnimatePresence>
    </>
  );
}

export function HomeActionModal({
  mode,
  sending,
  receivingAddress,
  address,
  activeAccount,
  accountsVerified,
  balances,
  settings,
  spend,
  locked,
  onSealBlocked,
  onVerified,
  onSendBusy,
  onClose,
  onSent,
}: {
  mode: "receive" | "send";
  sending: boolean;
  receivingAddress: string | null;
  address: string;
  activeAccount: number;
  accountsVerified: boolean;
  balances: Balances | null;
  settings: Settings | null;
  spend: SpendView | null;
  locked: boolean;
  onSealBlocked: () => void;
  onVerified: (status: WalletStatus) => void;
  onSendBusy: (busy: boolean) => void;
  onClose: () => void;
  onSent: () => void;
}) {
  const dialogRef = useDialogFocus(() => {
    if (!sending) onClose();
  });

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={(e) => {
        if (!sending && e.target === e.currentTarget) onClose();
      }}
      className={modalOverlay}
    >
      <section
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={mode === "receive" ? t("받기", "Receive") : t("보내기", "Send")}
        className="w-full max-w-[440px] my-auto outline-none shadow-[var(--shadow-lift)] rounded-[var(--radius-card)]"
      >
        {mode === "receive" ? (
          <ReceiveCard
            address={receivingAddress}
            activeAccount={activeAccount}
            accountsVerified={accountsVerified}
            onVerified={onVerified}
            onClose={onClose}
          />
        ) : (
          <SendCard
            usdcBalance={balances?.usdc}
            ethBalance={balances?.eth}
            settings={settings}
            spend={spend}
            account={activeAccount}
            address={address}
            locked={locked}
            onSealBlocked={onSealBlocked}
            onBusy={onSendBusy}
            onClose={onClose}
            onSent={onSent}
          />
        )}
      </section>
    </motion.div>
  );
}
