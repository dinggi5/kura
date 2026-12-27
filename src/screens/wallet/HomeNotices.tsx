// 큰 창 홈의 활성 상태 배너 묶음(승인 대기·긴급 잠금·자율 결제·백업·레거시 Arc·설정 오류·업데이트) 및 잠금 오류 알림.

import { X } from "lucide-react";
import { isPositiveUsdc } from "@/lib/autopay";
import { isLegacyArcChain } from "@/lib/chain";
import { t } from "@/lib/i18n";
import type { PaymentRequest, SessionStatus, Settings, WalletStatus } from "@/lib/types";
import type { UpdateHook } from "@/lib/useUpdate";
import {
  ApprovalElsewhereBanner,
  BackupNag,
  LegacyArcBanner,
  LockBanner,
  SettingsBrokenBanner,
  UpdateBanner,
} from "@/components/banners";
import { SessionBar } from "@/components/SessionBar";
import { MigrationNotice } from "@/components/WalletPasswordAction";
import type { SettingsGroupId } from "@/screens/SettingsScreen";

export function HomeNotices({
  migrationPending,
  onWalletUpdated,
  pending,
  locked,
  session,
  backedUp,
  settings,
  settingsBroken,
  update,
  onToggleLock,
  onOpenUnlock,
  onLockSession,
  onBackup,
  onOpenSettings,
}: {
  migrationPending?: boolean;
  onWalletUpdated: (next: WalletStatus) => void;
  pending: PaymentRequest | null;
  locked: boolean;
  session: SessionStatus;
  backedUp: boolean;
  settings: Settings | null;
  settingsBroken: boolean;
  update: UpdateHook;
  onToggleLock: () => void;
  onOpenUnlock: () => void;
  onLockSession: () => void;
  onBackup: () => void;
  onOpenSettings: (group?: SettingsGroupId) => void;
}) {
  const showSessionBar =
    !locked &&
    (session.verification_required ||
      session.daily_limit_required ||
      isPositiveUsdc(session.auto_limit) ||
      session.unlocked);

  const hasNotices = Boolean(
    migrationPending ||
      pending ||
      locked ||
      showSessionBar ||
      !backedUp ||
      isLegacyArcChain(settings?.chain_id) ||
      settingsBroken ||
      (update.info && !update.bannerHidden),
  );

  if (!hasNotices) return null;

  return (
    <div className="mb-6 flex flex-col gap-3">
      {migrationPending && <MigrationNotice onComplete={onWalletUpdated} />}
      {pending && <ApprovalElsewhereBanner />}
      {locked && <LockBanner onUnlock={onToggleLock} />}
      {showSessionBar && (
        <SessionBar
          session={session}
          settings={settings}
          onUnlock={onOpenUnlock}
          onLock={onLockSession}
          onOpenSettings={() => onOpenSettings("pay")}
        />
      )}
      {!backedUp && <BackupNag onBackup={onBackup} />}
      {isLegacyArcChain(settings?.chain_id) && (
        <LegacyArcBanner onOpenSettings={() => onOpenSettings("network")} />
      )}
      {settingsBroken && <SettingsBrokenBanner />}
      {update.info && !update.bannerHidden && (
        <UpdateBanner
          version={update.info.version}
          onOpen={() => {
            update.hideBanner();
            onOpenSettings("about");
          }}
          onHide={update.hideBanner}
        />
      )}
    </div>
  );
}

export function LockErrorAlert({
  error,
  onRetry,
  onDismiss,
}: {
  error: string | null;
  onRetry: () => void;
  onDismiss: () => void;
}) {
  if (!error) return null;
  return (
    <div
      role="alert"
      className="flex w-full max-w-md win:max-w-[600px] items-center gap-3 rounded-[var(--radius-card)] bg-danger-tint px-4 py-3 text-sm text-danger"
    >
      <p className="min-w-0 flex-1 break-words">{error}</p>
      <button type="button" onClick={onRetry} className="shrink-0 font-medium underline">
        {t("다시 시도", "Retry")}
      </button>
      <button type="button" onClick={onDismiss} aria-label={t("잠금 오류 닫기", "Dismiss lock error")} className="shrink-0 p-1 hover:text-danger-hover">
        <X size={14} />
      </button>
    </div>
  );
}
