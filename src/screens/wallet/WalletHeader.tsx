// 지갑 메인 화면 상단 헤더·AI 연결 배지·상태 배너 모음.
// 팝오버에서는 상단에 기능 아이콘을 배치하고, 큰 창에서는 왼쪽 80px 아이콘 레일에 위임한다.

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
import type { ProjectView } from "@/lib/agentTypes";
import type { Account, AgentStatus, PaymentRequest, SessionStatus, Settings } from "@/lib/types";
import type { ChainConfig } from "@/lib/chain";
import type { UpdateHook } from "@/lib/useUpdate";
import { isPositiveUsdc } from "@/lib/autopay";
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
import { ProjectBar } from "@/components/ProjectBar";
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
  project,
  onEndProject,
  projectEndBusy,
  projectEndError,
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
  project: ProjectView | null;
  onEndProject: () => void;
  projectEndBusy: boolean;
  projectEndError: string | null;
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
    <div className={cn("w-full flex flex-col gap-3.5", !isWindow && "max-w-md")}>
      <header className="flex items-center justify-between gap-3 text-sm">
        <button
          type="button"
          onClick={unlessSending(onOpenAccounts)}
          aria-label={t("계정 바꾸기", "Switch account")}
          className={cn(
            // 긴 계정 이름이 헤더 우측 요소를 밀어내지 않도록 min-w-0 으로 말줄임을 허용한다.
            "group flex min-w-0 items-center gap-2 -ml-2 px-2 py-1 rounded-[var(--radius-pill)]",
            "text-ink-900 font-medium tracking-tight",
            "hover:bg-surface transition-colors duration-[var(--duration-base)]",
          )}
        >
          <span className="inline-block w-1.5 h-1.5 shrink-0 rounded-full bg-ok" aria-hidden />
          <span className="truncate">{accountName(account)}</span>
          <ChevronDown
            size={13}
            className="shrink-0 text-ink-300 group-hover:text-ink-700 transition-colors"
          />
        </button>

        {isWindow ? (
          <span
            className={cn(
              "shrink-0 text-sm tracking-tight",
              chain.testnet ? "text-ink-500" : "text-ok font-medium",
            )}
          >
            {chain.name}
          </span>
        ) : (
          <div className="flex shrink-0 items-center gap-1">
            <span
              className={cn(
                "mr-1 tracking-tight",
                chain.testnet ? "text-ink-500" : "text-ok font-medium",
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
                  : t("긴급 잠금 (모든 결제·송금 차단)", "Emergency lock (blocks all payments and transfers)")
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
              label={t("복구 문구 백업", "Back up recovery phrase")}
              tone={backedUp ? "default" : "danger"}
            >
              <KeyRound size={14} />
            </HeaderIconButton>
            <HeaderIconButton onClick={unlessSending(onOpenSettings)} label={t("설정", "Settings")}>
              <SettingsIcon size={14} />
            </HeaderIconButton>
            <HeaderIconButton
              onClick={() => invoke("open_app_window").catch(() => {})}
              label={t("창으로 열기", "Open in window")}
            >
              <Maximize2 size={13} />
            </HeaderIconButton>
          </div>
        )}
      </header>

      <div className="flex min-w-0">
        <AgentBadge
          connected={agent.connected}
          ready={ready}
          client={agent.client}
          onClick={unlessSending(onOpenConnect)}
        />
      </div>

      {isWindow && pending && <ApprovalElsewhereBanner />}
      {locked && <LockBanner onUnlock={onToggleLock} />}
      {!locked && (
        session.verification_required ||
        session.daily_limit_required ||
        isPositiveUsdc(session.auto_limit) ||
        session.unlocked
      ) && (
        <SessionBar
          session={session}
          settings={settings}
          onUnlock={unlessSending(onOpenUnlock)}
          onLock={onLockSession}
          onOpenSettings={unlessSending(onOpenSettings)}
        />
      )}
      <ProjectBar project={project} onEnd={onEndProject} busy={projectEndBusy} error={projectEndError} />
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
