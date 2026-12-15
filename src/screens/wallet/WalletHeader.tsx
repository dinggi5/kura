// 지갑 메인 화면 상단 헤더·AI 연결 배지·상태 배너 모음.

import { invoke } from "@tauri-apps/api/core";
import {
  ChevronDown,
  HelpCircle,
  History,
  KeyRound,
  Maximize2,
  Settings as SettingsIcon,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import type { Account, AgentStatus, PaymentRequest, SessionStatus, Settings } from "@/lib/types";
import type { ChainConfig } from "@/lib/chain";
import type { UpdateHook } from "@/lib/useUpdate";
import { cn } from "@/lib/cn";
import { accountName } from "@/lib/format";
import { isLegacyArcChain } from "@/lib/chain";
import { AgentBadge, HeaderIconButton } from "@/components/ui";
import {
  ApprovalElsewhereBanner,
  BackupNag,
  LegacyArcBanner,
  LockBanner,
  SettingsBrokenBanner,
  UpdateBanner,
} from "@/components/banners";
import { SessionBar } from "@/components/SessionBar";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

export function WalletHeader({
  account,
  chain,
  locked,
  backedUp,
  agent,
  ready,
  pending,
  session,
  settings,
  settingsBroken,
  update,
  unlessSending,
  onOpenAccounts,
  onOpenHelp,
  onToggleLock,
  onOpenHistory,
  onOpenBackup,
  onOpenSettings,
  onOpenConnect,
  onOpenUnlock,
  onLockSession,
}: {
  account: Account;
  chain: ChainConfig;
  locked: boolean;
  backedUp: boolean;
  agent: AgentStatus;
  ready: boolean | null;
  pending: PaymentRequest | null;
  session: SessionStatus;
  settings: Settings | null;
  settingsBroken: boolean;
  update: UpdateHook;
  unlessSending: (fn: () => void) => () => void;
  onOpenAccounts: () => void;
  onOpenHelp: () => void;
  onToggleLock: () => void;
  onOpenHistory: () => void;
  onOpenBackup: () => void;
  onOpenSettings: () => void;
  onOpenConnect: () => void;
  onOpenUnlock: () => void;
  onLockSession: () => void;
}) {
  return (
    <div className="w-full max-w-md flex flex-col gap-4">
      <header className="flex items-center justify-between text-[12px]">
        <button
          type="button"
          onClick={onOpenAccounts}
          aria-label={t("계정 바꾸기", "Switch account")}
          className={cn(
            // 긴 계정 이름이 헤더 우측 아이콘을 밀어내지 않도록 min-w-0 으로 말줄임을 허용한다.
            "group flex min-w-0 items-center gap-2 -ml-1.5 pl-1.5 pr-2 py-1 rounded-full",
            "text-[var(--color-ink-900)] dark:text-[#E8E5DD] font-medium tracking-tight",
            "hover:bg-[var(--color-ivory-300)] dark:hover:bg-white/5",
            "transition-colors duration-[var(--duration-base)]",
          )}
        >
          <span className="inline-block w-1.5 h-1.5 rounded-full bg-[var(--color-accent)]" aria-hidden />
          <span className="truncate">{accountName(account)}</span>
          <ChevronDown
            size={12}
            className="shrink-0 text-[var(--color-ink-300)] group-hover:text-[var(--color-ink-700)] transition-colors"
          />
        </button>
        <div className="flex shrink-0 items-center gap-1.5">
          <span
            className={cn(
              "mr-1 tracking-tight",
              chain.testnet ? "text-[var(--color-ink-500)]" : "text-[var(--color-accent)] font-medium",
            )}
          >
            {chain.name}
          </span>
          <HeaderIconButton onClick={unlessSending(onOpenHelp)} label={t("도움말", "Help")}>
            <HelpCircle size={14} />
          </HeaderIconButton>
          <HeaderIconButton
            onClick={onToggleLock}
            label={
              locked
                ? t("긴급 잠금 해제", "Turn off emergency lock")
                : t("긴급 잠금 (모든 송금 차단)", "Emergency lock (blocks every payment)")
            }
            tone={locked ? "danger" : "default"}
          >
            {locked ? <ShieldAlert size={14} /> : <ShieldCheck size={14} />}
          </HeaderIconButton>
          <HeaderIconButton onClick={unlessSending(onOpenHistory)} label={t("거래 내역", "History")}>
            <History size={14} />
          </HeaderIconButton>
          <HeaderIconButton
            onClick={unlessSending(onOpenBackup)}
            label={t("시드 백업", "Back up your words")}
            tone={backedUp ? "default" : "warn"}
          >
            <KeyRound size={14} />
          </HeaderIconButton>
          <HeaderIconButton onClick={unlessSending(onOpenSettings)} label={t("설정", "Settings")}>
            <SettingsIcon size={14} />
          </HeaderIconButton>
          {!isWindow && (
            <HeaderIconButton
              onClick={() => invoke("open_app_window").catch(() => {})}
              label={t("창으로 열기", "Open in window")}
            >
              <Maximize2 size={13} />
            </HeaderIconButton>
          )}
        </div>
      </header>

      <div className="flex">
        <AgentBadge
          connected={agent.connected}
          ready={ready}
          client={agent.client}
          onClick={unlessSending(onOpenConnect)}
        />
      </div>

      {isWindow && pending && <ApprovalElsewhereBanner />}
      {locked && <LockBanner onUnlock={onToggleLock} />}
      {!locked && (Number(session.auto_limit) > 0 || session.unlocked) && (
        <SessionBar session={session} onUnlock={onOpenUnlock} onLock={onLockSession} />
      )}
      {!backedUp && <BackupNag onBackup={unlessSending(onOpenBackup)} />}
      {isLegacyArcChain(settings?.chain_id) && (
        <LegacyArcBanner onOpenSettings={unlessSending(onOpenSettings)} />
      )}
      {settingsBroken && <SettingsBrokenBanner />}
      {update.info && !update.bannerHidden && (
        <UpdateBanner
          version={update.info.version}
          onOpen={unlessSending(() => {
            update.hideBanner();
            onOpenSettings();
          })}
          onHide={update.hideBanner}
        />
      )}
    </div>
  );
}
