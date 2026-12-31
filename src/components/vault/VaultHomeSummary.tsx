// 홈 좌측 메인 축 및 420px 팝오버 잔액 카드 하단의 조용한 1줄 금고 요약.
// 미연결(idle · loading · unavailable · disconnected) 상태에서는 null 을 반환해 홈 밀도를 0 변경 유지한다.

import { cn } from "@/lib/cn";
import { fmtAmount } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isVaultPolicyExpired } from "@/lib/vaultCore";
import type { VaultLoadState, VaultSheetEntry } from "@/lib/vaultTypes";

export function VaultHomeSummary({
  state,
  locked,
  blocked,
  sending,
  compact = false,
  onOpen,
}: {
  state: VaultLoadState;
  locked: boolean;
  blocked: boolean;
  sending: boolean;
  compact?: boolean;
  onOpen: (entry?: VaultSheetEntry) => void;
}) {
  if (
    state.kind === "idle" ||
    state.kind === "loading" ||
    state.kind === "unavailable" ||
    state.kind === "disconnected"
  ) {
    return null;
  }

  const baseClass = cn(
    "flex flex-wrap items-baseline gap-x-2 gap-y-0.5 num min-w-0",
    compact ? "mt-2 text-sm" : "mt-2.5 text-md",
  );

  if (state.kind === "pending_deploy") {
    const failed = state.pending.failed;
    return (
      <p className={cn(baseClass, failed ? "text-danger" : "text-ink-500")}>
        <span>
          {failed
            ? t("금고 배포 실패", "Vault deployment failed")
            : t("금고 배포 확인 중", "Confirming vault deployment")}
        </span>
        <span aria-hidden className="text-ink-300">·</span>
        <button
          type="button"
          onClick={() => onOpen("overview")}
          disabled={sending}
          className={cn(
            "font-medium transition-colors disabled:opacity-45",
            failed ? "text-danger hover:underline" : "text-ink-700 hover:text-ink-900",
          )}
        >
          {failed ? t("확인", "Inspect") : t("상태 보기", "View status")}
        </button>
      </p>
    );
  }

  if (state.kind === "error") {
    return (
      <p className={cn(baseClass, "text-danger")}>
        <span>{t("금고 확인 필요", "Vault needs attention")}</span>
        <span aria-hidden className="opacity-50">·</span>
        <button
          type="button"
          onClick={() => onOpen("overview")}
          disabled={sending}
          className="font-medium underline underline-offset-2 hover:text-danger-hover disabled:opacity-45"
        >
          {t("보기", "Review")}
        </button>
      </p>
    );
  }

  const { vault } = state;
  const expired = isVaultPolicyExpired(vault.policy, vault.blockTimestamp);
  const canPullEntry = vault.isSpender && !vault.paused && !expired;
  const pullDisabled = sending || locked || blocked;

  return (
    <div className={cn(baseClass, "text-ink-500")}>
      <button
        type="button"
        onClick={() => onOpen("overview")}
        disabled={sending}
        className="inline-flex items-baseline gap-1.5 text-ink-700 hover:text-ink-900 transition-colors disabled:opacity-45"
      >
        <span>{t("금고", "Vault")}</span>
        <span className="font-medium text-ink-900">{fmtAmount(vault.balanceUsdc, 2, 2)} USDC</span>
      </button>
      {vault.paused && (
        <>
          <span aria-hidden className="text-ink-300">·</span>
          <span className="text-danger font-medium">{t("정지됨", "Paused")}</span>
        </>
      )}
      {!vault.paused && expired && (
        <>
          <span aria-hidden className="text-ink-300">·</span>
          <span className="text-ink-500">{t("만료됨", "Expired")}</span>
        </>
      )}
      <span aria-hidden className="text-ink-300">·</span>
      {canPullEntry ? (
        <button
          type="button"
          onClick={() => onOpen("pull")}
          disabled={pullDisabled}
          className="font-medium text-ok hover:text-ok-hover transition-colors disabled:opacity-45"
        >
          {t("충전", "Pull")}
        </button>
      ) : (
        <button
          type="button"
          onClick={() => onOpen("overview")}
          disabled={sending}
          className="font-medium text-ink-700 hover:text-ink-900 transition-colors disabled:opacity-45"
        >
          {t("관리", "Manage")}
        </button>
      )}
    </div>
  );
}
