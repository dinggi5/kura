// 금고 관리 시트 개요 뷰 — 미지원·미연결·배포 대기·오류 상태를 표시하고 연결 상태는 VaultConnectedView 에 위임한다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import type { Account, WalletStatus } from "@/lib/types";
import { extractVaultErrorDetail, isPendingDeployStale, parseVaultErrorCode } from "@/lib/vaultCore";
import { vaultErrorMessage } from "@/lib/vaultFormat";
import type { VaultLoadState, VaultStatus } from "@/lib/vaultTypes";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { Addr, IconButton, Skel, useDelayed } from "@/components/win";
import { VaultConnectedView } from "./VaultConnectedView";

export function VaultOverview({
  state,
  refreshing,
  locked,
  blocked,
  accounts,
  accountsVerified,
  onRefresh,
  onDisconnected,
  onWalletUpdated,
  onSealBlocked,
  onGoCreate,
  onGoConnect,
  onGoDeposit,
  onGoPull,
  onGoPolicy,
  onGoPause,
  onGoUnpause,
  onGoWithdraw,
}: {
  state: VaultLoadState;
  refreshing: boolean;
  locked: boolean;
  blocked: boolean;
  accounts: Account[];
  accountsVerified: boolean;
  onRefresh: () => void;
  onDisconnected: (next: VaultStatus) => void;
  onWalletUpdated: (next: WalletStatus) => void;
  onSealBlocked: () => void;
  onGoCreate: () => void;
  onGoConnect: () => void;
  onGoDeposit: () => void;
  onGoPull: () => void;
  onGoPolicy: (asCalldata: boolean) => void;
  onGoPause: (asCalldata: boolean) => void;
  onGoUnpause: (asCalldata: boolean) => void;
  onGoWithdraw: (asCalldata: boolean) => void;
}) {
  const chain = useChain();
  const [confirmDisconnect, setConfirmDisconnect] = useState(false);
  const [confirmStaleDisconnect, setConfirmStaleDisconnect] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [opError, setOpError] = useState<string | null>(null);
  const [, tickNow] = useState(0);
  const busyRef = useRef(false);
  const late = useDelayed(state.kind === "loading" || state.kind === "idle", 300);

  const pendingConnectedAt = state.kind === "pending_deploy" && !state.pending.failed ? state.pending.connectedAt : null;
  useEffect(() => {
    setConfirmStaleDisconnect(false);
    if (pendingConnectedAt === null) return;
    const h = setInterval(() => tickNow((n) => n + 1), 30_000);
    return () => clearInterval(h);
  }, [pendingConnectedAt]);

  async function disconnect() {
    if (busyRef.current) return;
    busyRef.current = true;
    setDisconnecting(true);
    setOpError(null);
    try {
      const next = await invoke<VaultStatus>("disconnect_vault", { chainId: chain.id });
      setConfirmDisconnect(false);
      setConfirmStaleDisconnect(false);
      onDisconnected(next);
    } catch (e) {
      if (isSealBlocked(e)) {
        onSealBlocked();
        return;
      }
      const raw = String(e);
      setOpError(vaultErrorMessage(parseVaultErrorCode(raw), extractVaultErrorDetail(raw)));
    } finally {
      busyRef.current = false;
      setDisconnecting(false);
    }
  }

  async function switchToOwner(index: number) {
    if (busyRef.current) return;
    busyRef.current = true;
    setSwitching(true);
    setOpError(null);
    try {
      const next = await invoke<WalletStatus>("switch_account", { index });
      onWalletUpdated(next);
    } catch (e) {
      setOpError(String(e));
    } finally {
      busyRef.current = false;
      setSwitching(false);
    }
  }

  if (state.kind === "idle" || state.kind === "loading") {
    return (
      <div className="mt-5 min-h-[120px] space-y-3">
        {late && (
          <>
            <Skel className="h-7 w-40" />
            <Skel className="h-4 w-56" />
            <Skel className="h-11 w-full" />
          </>
        )}
      </div>
    );
  }

  if (state.kind === "unavailable") {
    return (
      <div className="mt-5 space-y-2">
        <p className="text-md text-ink-900">
          {t("이 네트워크에서는 아직 온체인 금고를 쓸 수 없습니다.", "On-chain vaults aren't available on this network yet.")}
        </p>
        <p className="text-sm leading-relaxed text-ink-500">
          {t(
            "설정에서 Base 테스트넷으로 전환하면 온체인 금고 생성과 충전을 미리 시험할 수 있습니다.",
            "Switch to Base Testnet in Settings to try creating and pulling from an on-chain vault.",
          )}
        </p>
      </div>
    );
  }

  if (state.kind === "disconnected") {
    const writeBlocked = locked || blocked;
    return (
      <div className="mt-5 space-y-5">
        <p className="text-md leading-relaxed text-ink-700">
          {t(
            "큰 자금을 비수탁 온체인 금고에 따로 보관하고, 정해 둔 한도 안에서만 핫월렛으로 충전합니다.",
            "Keep larger funds in a non-custodial on-chain vault and pull to your hot wallet only within on-chain limits.",
          )}
        </p>
        <div className="space-y-2.5">
          <button type="button" onClick={onGoCreate} disabled={writeBlocked} className={primaryBtn}>
            {t("새 금고 만들기", "Create new vault")}
          </button>
          <button type="button" onClick={onGoConnect} disabled={blocked} className={cn(secondaryBtn, "w-full h-11")}>
            {t("기존 금고 연결", "Connect existing vault")}
          </button>
        </div>
        {locked && (
          <p className="text-sm text-danger">
            {t("긴급 잠금 중에는 새 금고를 만들 수 없습니다.", "Emergency lock is on. Unlock first to create a vault.")}
          </p>
        )}
      </div>
    );
  }

  if (state.kind === "pending_deploy") {
    const { pending } = state;
    return (
      <div className="mt-5 space-y-4">
        <div className="flex items-center justify-between gap-2">
          <span className={cn("inline-flex items-center gap-2 text-md font-medium", pending.failed ? "text-danger" : "text-ink-900")}>
            {!pending.failed && <Loader2 size={15} className="animate-spin text-ok" />}
            {pending.failed
              ? t("금고 배포가 실패했습니다.", "Vault deployment failed.")
              : t("온체인 배포를 확인하고 있습니다.", "Confirming on-chain deployment.")}
          </span>
          <IconButton label={t("새로 확인", "Refresh")} onClick={onRefresh} disabled={refreshing}>
            <RefreshCw size={14} className={refreshing ? "animate-spin" : ""} />
          </IconButton>
        </div>

        <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-2 text-sm">
          <div>
            <dt className="text-ink-500">{t("예정 금고 주소", "Vault address")}</dt>
            <dd className="mt-0.5">
              <Addr value={pending.address} explorer={explorerAddrUrl(chain, pending.address)} />
            </dd>
          </div>
          <div className="flex items-center justify-between gap-2">
            <dt className="text-ink-500">{t("배포 거래", "Deploy tx")}</dt>
            <dd>
              <button
                type="button"
                onClick={() => openUrl(chain.explorerTx + pending.txHash).catch(() => {})}
                className="inline-flex items-center gap-1 font-mono text-sm text-ink-700 hover:text-ink-900"
              >
                {shortenAddress(pending.txHash)}
                <ExternalLink size={12} />
              </button>
            </dd>
          </div>
        </dl>

        {opError && <p role="alert" className="text-sm text-danger break-words">{opError}</p>}

        {pending.failed ? (
          <button
            type="button"
            onClick={() => void disconnect()}
            disabled={disconnecting}
            className={cn(secondaryBtn, "w-full h-11 text-danger")}
          >
            {disconnecting && <Loader2 size={14} className="animate-spin" />}
            {t("연결 해제 후 다시 만들기", "Disconnect and start over")}
          </button>
        ) : isPendingDeployStale(pending.connectedAt) ? (
          confirmStaleDisconnect ? (
            <div className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-3 text-sm">
              <p className="text-ink-700 leading-relaxed">
                {t(
                  "익스플로러에서 배포 거래가 실패했거나 체인에 기록되지 않았을 때만 해제하십시오. 이미 배포된 금고는 주소로 다시 연결할 수 있습니다.",
                  "Disconnect only after confirming on the explorer that the deploy transaction failed or was dropped. An already deployed vault can be reconnected by address.",
                )}
              </p>
              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  disabled={disconnecting}
                  onClick={() => setConfirmStaleDisconnect(false)}
                  className={cn(secondaryBtn, "h-9 bg-bg border border-line text-sm")}
                >
                  {t("취소", "Cancel")}
                </button>
                <button
                  type="button"
                  disabled={disconnecting}
                  onClick={() => void disconnect()}
                  className={cn(secondaryBtn, "h-9 bg-bg border border-line text-sm text-danger font-semibold")}
                >
                  {disconnecting && <Loader2 size={13} className="animate-spin" />}
                  {t("연결 해제", "Disconnect")}
                </button>
              </div>
            </div>
          ) : (
            <div className="space-y-2 text-sm">
              <p className="text-ink-500 leading-relaxed">
                {t(
                  "배포 확인이 오래 걸리고 있습니다. 익스플로러에서 거래 상태를 확인한 뒤 필요하면 대기 연결을 해제할 수 있습니다.",
                  "Deployment confirmation is taking longer than usual. Check the explorer and disconnect if the transaction was dropped.",
                )}
              </p>
              <button
                type="button"
                onClick={() => setConfirmStaleDisconnect(true)}
                className="text-sm font-medium text-danger hover:underline underline-offset-2"
              >
                {t("대기 연결 해제", "Disconnect pending deployment")}
              </button>
            </div>
          )
        ) : null}
      </div>
    );
  }

  if (state.kind === "error") {
    return (
      <div className="mt-5 space-y-4">
        <p role="alert" className="rounded-[var(--radius-control)] bg-danger-tint px-4 py-3 text-sm leading-relaxed text-danger">
          {state.message}
        </p>
        {opError && <p role="alert" className="text-sm text-danger break-words">{opError}</p>}
        <div className="flex flex-col gap-2">
          <button type="button" onClick={onRefresh} disabled={refreshing} className={primaryBtn}>
            {refreshing && <Loader2 size={14} className="animate-spin" />}
            {t("다시 확인", "Retry")}
          </button>
          {state.canDisconnect && (
            <button
              type="button"
              onClick={() => void disconnect()}
              disabled={disconnecting}
              className={cn(secondaryBtn, "w-full h-11 text-danger")}
            >
              {disconnecting && <Loader2 size={14} className="animate-spin" />}
              {t("연결 해제", "Disconnect")}
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <VaultConnectedView
      vault={state.vault}
      refreshing={refreshing}
      locked={locked}
      blocked={blocked}
      accounts={accounts}
      accountsVerified={accountsVerified}
      confirmDisconnect={confirmDisconnect}
      setConfirmDisconnect={setConfirmDisconnect}
      disconnecting={disconnecting}
      switching={switching}
      opError={opError}
      onRefresh={onRefresh}
      onDisconnect={() => void disconnect()}
      onSwitchOwner={(idx) => void switchToOwner(idx)}
      onGoDeposit={onGoDeposit}
      onGoPull={onGoPull}
      onGoPolicy={onGoPolicy}
      onGoPause={onGoPause}
      onGoUnpause={onGoUnpause}
      onGoWithdraw={onGoWithdraw}
    />
  );
}
