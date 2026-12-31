// 온체인 금고 관리 시트 — 큰 창·420px 팝오버 공통 모달 호스트 및 내부 뷰 라우터.
// 쓰기 흐름 중 컨텍스트(체인·계정·잠금) 변경을 감시하고, 서명·전송 중에는 닫기와 언어 리로드를 차단한다.

import { useCallback, useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import { ArrowLeft } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { notifySync } from "@/lib/sync";
import type { Account, WalletStatus } from "@/lib/types";
import type { PolicyDraft } from "@/lib/vaultCore";
import type {
  VaultAction,
  VaultLoadState,
  VaultOwnerAction,
  VaultSheetEntry,
  VaultStatus,
} from "@/lib/vaultTypes";
import { CloseButton, modalCard, modalOverlay, useDialogFocus } from "@/components/ui";
import { VaultActionConfirm } from "./VaultActionConfirm";
import {
  VaultPauseConfirm,
  VaultPolicyEditForm,
  VaultWithdrawForm,
  type WithdrawDraft,
} from "./VaultAdminForms";
import { VaultCalldataView } from "./VaultCalldataView";
import { VaultCreateForm, type CreateVaultDraft } from "./VaultCreateForm";
import { VaultConnectForm, VaultDepositForm, VaultPullForm } from "./VaultMoveForms";
import { VaultOverview } from "./VaultOverview";

type VaultView =
  | { kind: "overview" }
  | { kind: "connect" }
  | { kind: "create"; draft?: CreateVaultDraft }
  | { kind: "deposit"; amount?: string }
  | { kind: "pull"; amount?: string }
  | { kind: "policy"; asCalldata: boolean; draft?: PolicyDraft }
  | { kind: "pause"; asCalldata: boolean }
  | { kind: "unpause"; asCalldata: boolean }
  | { kind: "withdraw"; asCalldata: boolean; draft?: WithdrawDraft }
  | { kind: "confirm"; id: number; action: VaultAction; returnTo: VaultView }
  | { kind: "calldata"; action: VaultOwnerAction; vaultAddress: string; returnTo: VaultView };

function viewTitle(view: VaultView): string {
  switch (view.kind) {
    case "overview":
      return t("온체인 금고", "On-chain vault");
    case "connect":
      return t("기존 금고 연결", "Connect vault");
    case "create":
      return t("새 금고 만들기", "Create vault");
    case "deposit":
      return t("금고 입금", "Deposit");
    case "pull":
      return t("금고에서 충전", "Pull from vault");
    case "policy":
      return t("충전 정책 수정", "Update policy");
    case "pause":
      return t("충전 일시정지", "Pause pulls");
    case "unpause":
      return t("충전 다시 열기", "Resume pulls");
    case "withdraw":
      return t("긴급 회수", "Emergency withdraw");
    case "confirm":
      return t("비밀번호로 승인", "Approve with password");
    case "calldata":
      return t("소유자 콜데이터", "Owner calldata");
  }
}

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
  onActionDone: () => void;
  onWalletUpdated: (next: WalletStatus) => void;
  onSealBlocked: () => void;
  onBusyChange: (busy: boolean) => void;
  onClose: () => void;
}) {
  const chain = useChain();
  const [view, setView] = useState<VaultView>(() => {
    if (entry === "pull" && state.kind === "connected" && state.vault.isSpender && !locked && !blocked) {
      return { kind: "pull" };
    }
    if (entry === "deposit" && state.kind === "connected" && !locked && !blocked) {
      return { kind: "deposit" };
    }
    return { kind: "overview" };
  });
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const confirmSeqRef = useRef(0);

  const handleBusy = useCallback(
    (next: boolean) => {
      busyRef.current = next;
      setBusy(next);
      onBusyChange(next);
    },
    [onBusyChange],
  );
  useEffect(() => () => onBusyChange(false), [onBusyChange]);

  const requestClose = () => {
    if (!busyRef.current) onClose();
  };
  const dialogRef = useDialogFocus(requestClose);

  // 체인 전환 시 진행 중인 쓰기 입력·미리보기를 즉시 비우고 개요로 되돌린다.
  const seenCtx = useRef({ chainId: chain.id, account: activeAccount, address: activeAddress });
  useEffect(() => {
    const prev = seenCtx.current;
    const chainChanged = prev.chainId !== chain.id;
    const accountChanged = prev.account !== activeAccount || prev.address !== activeAddress;
    seenCtx.current = { chainId: chain.id, account: activeAccount, address: activeAddress };
    if (busyRef.current) return;
    if (chainChanged || (accountChanged && view.kind !== "overview")) {
      setView({ kind: "overview" });
    }
  }, [chain.id, activeAccount, activeAddress, view.kind]);

  // 긴급 잠금·봉인 차단 시 직접 서명 뷰에서 개요로 안전 복귀한다(외부 소유자 콜데이터는 조회만 허용).
  useEffect(() => {
    if (busyRef.current) return;
    const isCalldataMode =
      view.kind === "calldata" ||
      ("asCalldata" in view && view.asCalldata);
    if ((locked && !isCalldataMode && view.kind !== "overview" && view.kind !== "connect") || (blocked && view.kind !== "overview")) {
      setView({ kind: "overview" });
    }
  }, [locked, blocked, view]);

  const vault = state.kind === "connected" ? state.vault : null;
  const effectiveView: VaultView =
    !vault &&
    (view.kind === "deposit" ||
      view.kind === "pull" ||
      view.kind === "policy" ||
      view.kind === "pause" ||
      view.kind === "unpause" ||
      view.kind === "withdraw")
      ? { kind: "overview" }
      : view;

  function openConfirm(action: VaultAction, returnTo: VaultView) {
    confirmSeqRef.current += 1;
    setView({ kind: "confirm", id: confirmSeqRef.current, action, returnTo });
  }

  function goBack() {
    if (busyRef.current) return;
    if (effectiveView.kind === "confirm" || effectiveView.kind === "calldata") {
      setView(effectiveView.returnTo);
      return;
    }
    setView({ kind: "overview" });
  }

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
        aria-label={viewTitle(effectiveView)}
        className={cn(modalCard, "max-w-[440px] px-6 py-6 outline-none")}
        onClick={(e) => e.stopPropagation()}
      >
        {!busy && <CloseButton onClose={requestClose} />}

        <div className="flex items-center gap-2 pr-7">
          {effectiveView.kind !== "overview" && !busy && (
            <button
              type="button"
              onClick={goBack}
              aria-label={t("뒤로", "Back")}
              className="text-ink-500 hover:text-ink-900 transition-colors"
            >
              <ArrowLeft size={16} />
            </button>
          )}
          <h2 className="text-md font-semibold tracking-tight text-ink-900 truncate">
            {viewTitle(effectiveView)}
          </h2>
          <span className="ml-auto shrink-0 text-sm text-ink-500">{chain.name}</span>
        </div>

        {effectiveView.kind === "overview" && (
          <VaultOverview
            state={state}
            refreshing={refreshing}
            locked={locked}
            blocked={blocked}
            accounts={accounts}
            accountsVerified={accountsVerified}
            onRefresh={onRefresh}
            onDisconnected={(next) => {
              onApplyStatus(next);
              notifySync();
            }}
            onWalletUpdated={onWalletUpdated}
            onSealBlocked={onSealBlocked}
            onGoCreate={() => setView({ kind: "create" })}
            onGoConnect={() => setView({ kind: "connect" })}
            onGoDeposit={() => setView({ kind: "deposit" })}
            onGoPull={() => setView({ kind: "pull" })}
            onGoPolicy={(asCalldata) => setView({ kind: "policy", asCalldata })}
            onGoPause={(asCalldata) => setView({ kind: "pause", asCalldata })}
            onGoUnpause={(asCalldata) => setView({ kind: "unpause", asCalldata })}
            onGoWithdraw={(asCalldata) => setView({ kind: "withdraw", asCalldata })}
          />
        )}

        {effectiveView.kind === "connect" && (
          <VaultConnectForm
            chainId={chain.id}
            onConnected={(next) => {
              onApplyStatus(next);
              notifySync();
              setView({ kind: "overview" });
            }}
            onSealBlocked={onSealBlocked}
          />
        )}

        {effectiveView.kind === "create" && (
          <VaultCreateForm
            chainId={chain.id}
            activeAccount={activeAccount}
            activeAddress={activeAddress}
            accounts={accounts}
            accountsVerified={accountsVerified}
            initial={effectiveView.draft}
            onSubmit={(action, draft) => openConfirm(action, { kind: "create", draft })}
          />
        )}

        {effectiveView.kind === "deposit" && vault && (
          <VaultDepositForm
            vault={vault}
            walletUsdc={walletUsdc}
            initialAmount={effectiveView.amount}
            onSubmit={(action, amount) => openConfirm(action, { kind: "deposit", amount })}
          />
        )}

        {effectiveView.kind === "pull" && vault && (
          <VaultPullForm
            vault={vault}
            initialAmount={effectiveView.amount}
            onSubmit={(action, amount) => openConfirm(action, { kind: "pull", amount })}
          />
        )}

        {effectiveView.kind === "policy" && vault && (
          <VaultPolicyEditForm
            vault={vault}
            accounts={accounts}
            accountsVerified={accountsVerified}
            asCalldata={effectiveView.asCalldata}
            initialDraft={effectiveView.draft}
            onSubmitAction={(action, draft) =>
              openConfirm(action, { kind: "policy", asCalldata: false, draft })
            }
            onSubmitCalldata={(action, draft) =>
              setView({
                kind: "calldata",
                action,
                vaultAddress: vault.address,
                returnTo: { kind: "policy", asCalldata: true, draft },
              })
            }
          />
        )}

        {(effectiveView.kind === "pause" || effectiveView.kind === "unpause") && vault && (
          <VaultPauseConfirm
            vault={vault}
            mode={effectiveView.kind}
            asCalldata={effectiveView.asCalldata}
            onCancel={() => setView({ kind: "overview" })}
            onConfirmAction={(action) => openConfirm(action, effectiveView)}
            onConfirmCalldata={(action) =>
              setView({ kind: "calldata", action, vaultAddress: vault.address, returnTo: effectiveView })
            }
          />
        )}

        {effectiveView.kind === "withdraw" && vault && (
          <VaultWithdrawForm
            vault={vault}
            activeAddress={activeAddress}
            asCalldata={effectiveView.asCalldata}
            initialDraft={effectiveView.draft}
            onSubmitAction={(action, draft) =>
              openConfirm(action, { kind: "withdraw", asCalldata: false, draft })
            }
            onSubmitCalldata={(action, draft) =>
              setView({
                kind: "calldata",
                action,
                vaultAddress: vault.address,
                returnTo: { kind: "withdraw", asCalldata: true, draft },
              })
            }
          />
        )}

        {effectiveView.kind === "confirm" && (
          <VaultActionConfirm
            key={effectiveView.id}
            action={effectiveView.action}
            chainId={chain.id}
            account={activeAccount}
            locked={locked || blocked}
            onSealBlocked={() => {
              onSealBlocked();
              onClose();
            }}
            onBusy={handleBusy}
            onDone={() => {
              handleBusy(false);
              onActionDone();
              setView({ kind: "overview" });
            }}
          />
        )}

        {effectiveView.kind === "calldata" && (
          <VaultCalldataView
            vaultAddress={effectiveView.vaultAddress}
            chainId={chain.id}
            action={effectiveView.action}
            onSealBlocked={() => {
              onSealBlocked();
              onClose();
            }}
          />
        )}
      </motion.section>
    </motion.div>
  );
}
