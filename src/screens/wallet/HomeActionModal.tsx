// 홈 모달 호스트(받기 · 보내기 · 토큰 추가 · 토큰 제거) — 기존 ReceiveCard·SendCard·AddTokenSheet 안전 가드를 유지한다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence, motion } from "framer-motion";
import { AddTokenSheet } from "@/components/AddTokenSheet";
import { ReceiveCard } from "@/components/ReceiveCard";
import { RemoveTokenDialog } from "@/components/RemoveTokenDialog";
import { SendCard } from "@/components/SendCard";
import { modalOverlay, useDialogFocus } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { notifySync } from "@/lib/sync";
import type { Balances, Settings, SpendView, TokenBalance, WalletStatus } from "@/lib/types";
import type { SendPrefill } from "./useHomeCommand";

export type RemoveTokenTarget = { tok: TokenBalance; chainId: number };

export function HomeModals({
  actionMode,
  addTokenOpen,
  removeToken,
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
  onCloseRemoveToken,
  onSent,
  onTokensChanged,
  sendPrefill,
  sendKey,
}: {
  actionMode: "receive" | "send" | null;
  addTokenOpen: boolean;
  removeToken: RemoveTokenTarget | null;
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
  onCloseRemoveToken: () => void;
  onSent: () => void;
  onTokensChanged: () => Promise<void>;
  sendPrefill: SendPrefill | null;
  sendKey: number;
}) {
  const [removing, setRemoving] = useState(false);
  const [removeError, setRemoveError] = useState<string | null>(null);
  const removingRef = useRef(false);
  const targetKey = removeToken ? `${removeToken.chainId}:${removeToken.tok.address.toLowerCase()}` : "";
  const targetKeyRef = useRef(targetKey);
  targetKeyRef.current = targetKey;

  useEffect(() => {
    setRemoveError(null);
  }, [targetKey]);

  async function confirmRemove() {
    if (!removeToken || removingRef.current) return;
    const reqKey = targetKey;
    removingRef.current = true;
    setRemoving(true);
    setRemoveError(null);
    try {
      await invoke("remove_token", {
        address: removeToken.tok.address,
        expectedChainId: removeToken.chainId,
      });
      notifySync();
      onCloseRemoveToken();
      await onTokensChanged();
    } catch (e) {
      if (isSealBlocked(e)) {
        onSealBlocked();
        onCloseRemoveToken();
        return;
      }
      if (targetKeyRef.current === reqKey) setRemoveError(String(e));
    } finally {
      removingRef.current = false;
      setRemoving(false);
    }
  }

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
            sendPrefill={sendPrefill}
            sendKey={sendKey}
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
      {removeToken && (
        <RemoveTokenDialog
          symbol={removeToken.tok.symbol}
          busy={removing}
          error={removeError}
          onCancel={() => { if (!removingRef.current) onCloseRemoveToken(); }}
          onConfirm={() => void confirmRemove()}
        />
      )}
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
  sendPrefill,
  sendKey,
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
  sendPrefill: SendPrefill | null;
  sendKey: number;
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
            key={sendKey}
            usdcBalance={balances?.usdc}
            ethBalance={balances?.eth}
            tokens={balances?.tokens}
            settings={settings}
            spend={spend}
            account={activeAccount}
            address={address}
            locked={locked}
            onSealBlocked={onSealBlocked}
            onBusy={onSendBusy}
            onClose={onClose}
            onSent={onSent}
            prefill={sendPrefill}
          />
        )}
      </section>
    </motion.div>
  );
}
