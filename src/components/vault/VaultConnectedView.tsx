// 연결된 온체인 금고 대시보드 — 잔액 · 입금/충전 · 기간 한도 게이지 · 소유자 관리 · 연결 해제.

import { Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { explorerAddrUrl, useChain } from "@/lib/chain";
import { accountName, fmtAmount, fmtExact, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account } from "@/lib/types";
import { isVaultPolicyExpired } from "@/lib/vaultCore";
import {
  formatVaultDuration,
  formatVaultTimestamp,
  vaultRoleLabel,
} from "@/lib/vaultFormat";
import type { VaultOnchainState } from "@/lib/vaultTypes";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { Addr, Eyebrow, Gauge, IconButton, Tag } from "@/components/win";

function periodFill(remainingUnits: string, limitUnits: string): number {
  try {
    const limit = BigInt(limitUnits);
    if (limit <= 0n) return 0;
    const rem = BigInt(remainingUnits);
    if (rem <= 0n) return 0;
    if (rem >= limit) return 1;
    return Number((rem * 1000n) / limit) / 1000;
  } catch {
    return 0;
  }
}

export function VaultConnectedView({
  vault,
  refreshing,
  locked,
  blocked,
  accounts,
  accountsVerified,
  confirmDisconnect,
  setConfirmDisconnect,
  disconnecting,
  switching,
  opError,
  onRefresh,
  onDisconnect,
  onSwitchOwner,
  onGoDeposit,
  onGoPull,
  onGoPolicy,
  onGoPause,
  onGoUnpause,
  onGoWithdraw,
}: {
  vault: VaultOnchainState;
  refreshing: boolean;
  locked: boolean;
  blocked: boolean;
  accounts: Account[];
  accountsVerified: boolean;
  confirmDisconnect: boolean;
  setConfirmDisconnect: (v: boolean) => void;
  disconnecting: boolean;
  switching: boolean;
  opError: string | null;
  onRefresh: () => void;
  onDisconnect: () => void;
  onSwitchOwner: (idx: number) => void;
  onGoDeposit: () => void;
  onGoPull: () => void;
  onGoPolicy: (asCalldata: boolean) => void;
  onGoPause: (asCalldata: boolean) => void;
  onGoUnpause: (asCalldata: boolean) => void;
  onGoWithdraw: (asCalldata: boolean) => void;
}) {
  const chain = useChain();
  const expired = isVaultPolicyExpired(vault.policy, vault.blockTimestamp);
  const writeBlocked = locked || blocked;
  const ownerAcct =
    vault.ownerAccountIndex !== null
      ? accounts.find((a) => a.index === vault.ownerAccountIndex) ?? null
      : null;
  const ownerLabel = ownerAcct
    ? accountName(ownerAcct)
    : t(`계정 ${(vault.ownerAccountIndex ?? 0) + 1}`, `Account ${(vault.ownerAccountIndex ?? 0) + 1}`);
  const fill = periodFill(vault.remainingInPeriodUnits, vault.policy.periodLimitUnits);
  const periodText = formatVaultDuration(vault.policy.periodDurationSecs);

  return (
    <div className="mt-4 space-y-6">
      <div>
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
              <span className="balance num text-lg text-ink-900">{fmtAmount(vault.balanceUsdc, 2, 2)}</span>
              <span className="text-sm font-medium text-ink-500">USDC</span>
              {vault.paused && <Tag tone="bad">{t("정지됨", "Paused")}</Tag>}
              {!vault.paused && expired && <Tag tone="bad">{t("만료됨", "Expired")}</Tag>}
            </div>
            <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-ink-500">
              <Addr value={vault.address} explorer={explorerAddrUrl(chain, vault.address)} />
              <span aria-hidden className="text-ink-300">·</span>
              <span>{vaultRoleLabel(vault.role)}</span>
              {vault.isExternalOwner && (
                <>
                  <span aria-hidden className="text-ink-300">·</span>
                  <span>{t("외부 소유자", "External owner")}</span>
                </>
              )}
            </div>
          </div>
          <IconButton label={t("금고 상태 새로고침", "Refresh vault")} onClick={onRefresh} disabled={refreshing}>
            <RefreshCw size={14} className={refreshing ? "animate-spin" : ""} />
          </IconButton>
        </div>

        <div className="mt-4 grid grid-cols-2 gap-2.5">
          <button type="button" onClick={onGoDeposit} disabled={writeBlocked} className={cn(secondaryBtn, "h-11")}>
            {t("입금", "Deposit")}
          </button>
          <button
            type="button"
            onClick={onGoPull}
            disabled={writeBlocked || !vault.isSpender}
            className={primaryBtn}
          >
            {t("충전", "Pull")}
          </button>
        </div>
        {!vault.isSpender && (
          <p className="mt-2 text-sm text-ink-500">
            {t("현재 계정은 충전 권한(spender)이 없어 충전할 수 없습니다.", "This account isn't the spender, so it cannot pull.")}
          </p>
        )}
      </div>

      <div className="space-y-4">
        <Gauge
          compact
          title={t(`기간 한도 (${periodText})`, `Period limit (${periodText})`)}
          total={`${fmtExact(vault.policy.periodLimitUsdc)} USDC`}
          value={
            vault.paused
              ? t("정지됨 · 충전 불가", "Paused · pulls blocked")
              : expired
                ? t("만료됨 · 충전 불가", "Expired · pulls blocked")
                : t(`${fmtExact(vault.remainingInPeriodUsdc)} USDC 남음`, `${fmtExact(vault.remainingInPeriodUsdc)} USDC left`)
          }
          fill={vault.paused || expired ? 0 : fill}
          muted={vault.paused || expired}
          track={!vault.paused && !expired}
        />

        <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-1.5 text-sm">
          <div className="flex items-baseline justify-between gap-3">
            <dt className="text-ink-500">{t("지금 충전 가능", "Available now")}</dt>
            <dd className="num font-medium text-ink-900">{fmtExact(vault.maxPullableUsdc)} USDC</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3">
            <dt className="text-ink-500">{t("1회 한도", "Per-pull limit")}</dt>
            <dd className="num text-ink-700">{fmtExact(vault.policy.perTxLimitUsdc)} USDC</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3">
            <dt className="text-ink-500">{t("허용 만료", "Expiry")}</dt>
            <dd className="num text-ink-700">
              {vault.policy.isUnlimitedExpiry
                ? t("무기한", "No expiry")
                : vault.policy.validUntil
                  ? formatVaultTimestamp(vault.policy.validUntil)
                  : "—"}
            </dd>
          </div>
          <div className="flex items-baseline justify-between gap-3">
            <dt className="text-ink-500">{t("충전 받는 주소", "Destination")}</dt>
            <dd className="font-mono text-ink-700">{shortenAddress(vault.policy.destination)}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-3">
            <dt className="text-ink-500">{t("소유자", "Owner")}</dt>
            <dd className="font-mono text-ink-700">{shortenAddress(vault.owner)}</dd>
          </div>
        </dl>
      </div>

      <div className="space-y-3">
        <Eyebrow>{t("소유자 관리", "Owner controls")}</Eyebrow>
        {vault.isOwner ? (
          <div className="grid grid-cols-3 gap-2">
            <button
              type="button"
              disabled={writeBlocked}
              onClick={() => onGoPolicy(false)}
              className={cn(secondaryBtn, "text-sm px-2")}
            >
              {t("정책 수정", "Policy")}
            </button>
            <button
              type="button"
              disabled={writeBlocked}
              onClick={() => (vault.paused ? onGoUnpause(false) : onGoPause(false))}
              className={cn(secondaryBtn, "text-sm px-2")}
            >
              {vault.paused ? t("다시 열기", "Resume") : t("일시정지", "Pause")}
            </button>
            <button
              type="button"
              disabled={writeBlocked}
              onClick={() => onGoWithdraw(false)}
              className={cn(secondaryBtn, "text-sm px-2 text-danger")}
            >
              {t("긴급 회수", "Withdraw")}
            </button>
          </div>
        ) : !vault.isExternalOwner && vault.ownerAccountIndex !== null ? (
          <div className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-2.5 text-sm">
            <p className="text-ink-700">
              {t(
                `이 금고의 소유자는 ${ownerLabel}입니다. 해당 계정으로 전환하면 앱에서 바로 관리할 수 있습니다.`,
                `This vault is owned by ${ownerLabel}. Switch to that account to manage it directly.`,
              )}
            </p>
            <div className="flex flex-wrap items-center gap-2">
              {accountsVerified && (
                <button
                  type="button"
                  disabled={switching}
                  onClick={() => onSwitchOwner(vault.ownerAccountIndex!)}
                  className={cn(secondaryBtn, "h-9 px-3.5 text-sm bg-bg border border-line")}
                >
                  {switching && <Loader2 size={13} className="animate-spin" />}
                  {t(`계정 전환 (${ownerLabel})`, `Switch to ${ownerLabel}`)}
                </button>
              )}
              <button
                type="button"
                disabled={blocked}
                onClick={() => onGoWithdraw(true)}
                className="text-sm text-ink-500 hover:text-ink-900 underline underline-offset-2"
              >
                {t("콜데이터 복사", "Copy calldata")}
              </button>
            </div>
          </div>
        ) : (
          <div className="space-y-2.5">
            <p className="text-sm leading-relaxed text-ink-500">
              {t(
                "외부 지갑이 소유한 금고입니다. 관리 작업은 콜데이터를 복사해 소유자 지갑에서 서명하십시오.",
                "Owned by an external wallet. Copy the calldata below and sign it with the owner wallet.",
              )}
            </p>
            <div className="grid grid-cols-3 gap-2">
              <button
                type="button"
                disabled={blocked}
                onClick={() => onGoPolicy(true)}
                className={cn(secondaryBtn, "text-sm px-2")}
              >
                {t("정책 콜데이터", "Policy data")}
              </button>
              <button
                type="button"
                disabled={blocked}
                onClick={() => (vault.paused ? onGoUnpause(true) : onGoPause(true))}
                className={cn(secondaryBtn, "text-sm px-2")}
              >
                {vault.paused ? t("재개 콜데이터", "Resume data") : t("정지 콜데이터", "Pause data")}
              </button>
              <button
                type="button"
                disabled={blocked}
                onClick={() => onGoWithdraw(true)}
                className={cn(secondaryBtn, "text-sm px-2 text-danger")}
              >
                {t("회수 콜데이터", "Withdraw data")}
              </button>
            </div>
          </div>
        )}
      </div>

      {opError && <p role="alert" className="text-sm text-danger break-words">{opError}</p>}

      <div className="pt-1">
        {confirmDisconnect ? (
          <div className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-3 text-sm">
            <p className="text-ink-700 leading-relaxed">
              {t(
                "이 기기의 금고 연결 표시만 해제합니다. 온체인 금고와 보관된 자금에는 영향이 없습니다.",
                "Removes the vault link from this device only. Your on-chain vault and funds stay untouched.",
              )}
            </p>
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                disabled={disconnecting}
                onClick={() => setConfirmDisconnect(false)}
                className={cn(secondaryBtn, "h-9 bg-bg border border-line text-sm")}
              >
                {t("취소", "Cancel")}
              </button>
              <button
                type="button"
                disabled={disconnecting}
                onClick={onDisconnect}
                className={cn(secondaryBtn, "h-9 bg-bg border border-line text-sm text-danger font-semibold")}
              >
                {disconnecting && <Loader2 size={13} className="animate-spin" />}
                {t("연결 해제", "Disconnect")}
              </button>
            </div>
          </div>
        ) : (
          <button
            type="button"
            onClick={() => setConfirmDisconnect(true)}
            className="text-sm text-ink-500 hover:text-ink-900 transition-colors"
          >
            {t("이 기기에서 연결 해제", "Disconnect from this device")}
          </button>
        )}
      </div>
    </div>
  );
}
