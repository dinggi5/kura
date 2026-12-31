// 온체인 금고 모달 시트 — 420px 팝오버 및 홈 빠른 충전 진입용 모달 래퍼.

import { useCallback, useRef, useState } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import type { Account, WalletStatus } from "@/lib/types";
import type { VaultExecResult, VaultLoadState, VaultSheetEntry, VaultStatus } from "@/lib/vaultTypes";
import { CloseButton, modalCard, modalOverlay, useDialogFocus } from "@/components/ui";
import { VaultPanel } from "./VaultPanel";

export function VaultSheet({
  entry,
  state,
  refreshing,
  activeAccount,
  activeAddress,
  accounts,
  accountsVerified,
  walletUsdc,
  locked,
  blocked,
  onRefresh,
  onApplyStatus,
  onActionDone,
  onWalletUpdated,
  onSealBlocked,
  onBusyChange,
  onClose,
}: {
  entry: VaultSheetEntry;
  state: VaultLoadState;
  refreshing: boolean;
  activeAccount: number;
  activeAddress: string;
  accounts: Account[];
  accountsVerified: boolean;
  walletUsdc: string | undefined;
  locked: boolean;
  blocked: boolean;
  onRefresh: () => void;
  onApplyStatus: (next: VaultStatus) => void;
  onActionDone: (result?: VaultExecResult) => void;
  onWalletUpdated: (next: WalletStatus) => void;
  onSealBlocked: () => void;
  onBusyChange: (busy: boolean) => void;
  onClose: () => void;
}) {
  const [title, setTitle] = useState(() => t("온체인 금고", "On-chain vault"));
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);

  const handleBusy = useCallback(
    (next: boolean) => {
      busyRef.current = next;
      setBusy(next);
      onBusyChange(next);
    },
    [onBusyChange],
  );

  const requestClose = () => {
    if (!busyRef.current) onClose();
  };
  const dialogRef = useDialogFocus(requestClose);

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      className={modalOverlay}
      onClick={(e) => {
        if (e.target === e.currentTarget) requestClose();
      }}
    >
      <motion.section
        ref={dialogRef}
        tabIndex={-1}
        initial={{ scale: 0.97, opacity: 0, y: 8 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.98, opacity: 0 }}
        transition={{ duration: 0.18, ease: [0.25, 0.1, 0.3, 1] }}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={cn(modalCard, "max-w-[440px] px-6 py-6 outline-none")}
        onClick={(e) => e.stopPropagation()}
      >
        {!busy && <CloseButton onClose={requestClose} />}
        <VaultPanel
          variant="modal"
          entry={entry}
          state={state}
          refreshing={refreshing}
          activeAccount={activeAccount}
          activeAddress={activeAddress}
          accounts={accounts}
          accountsVerified={accountsVerified}
          walletUsdc={walletUsdc}
          locked={locked}
          blocked={blocked}
          onRefresh={onRefresh}
          onApplyStatus={onApplyStatus}
          onActionDone={(res) => {
            onActionDone(res);
            onClose();
          }}
          onWalletUpdated={onWalletUpdated}
          onSealBlocked={() => {
            onSealBlocked();
            onClose();
          }}
          onBusyChange={handleBusy}
          onTitleChange={setTitle}
        />
      </motion.section>
    </motion.div>
  );
}
