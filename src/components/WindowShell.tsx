// 큰 창(window) 전용 80px 아이콘 레일 셸(흰 → 회색 → 흰 3단 위계) 및 하위 화면 래퍼.

import { useEffect, useRef } from "react";
import { motion, useReducedMotion } from "framer-motion";
import {
  Database,
  HelpCircle,
  History,
  Home,
  KeyRound,
  Plug,
  Settings as SettingsIcon,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { shell } from "@/components/ui";
import { SealBanner } from "./SealDialogs";

/** 스위스 미니멀 금고 아이콘(둥근 프레임 + 중앙 잠금 원, lucide 스트로크 규격 일치). */
function VaultGlyph({ size = 18 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.85}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <rect x="3.5" y="4.5" width="17" height="15" rx="3" />
      <circle cx="12" cy="12" r="2.25" />
    </svg>
  );
}

export type AppTab = "home" | "vault" | "history" | "services" | "connect" | "backup" | "help" | "settings";

function RailButton({
  icon,
  label,
  active,
  disabled,
  tone = "default",
  dot,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  active?: boolean;
  disabled?: boolean;
  tone?: "default" | "danger";
  dot?: "ok" | "danger";
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      className={cn(
        "group relative w-10 h-10 rounded-[10px] grid place-items-center",
        "transition-colors duration-[var(--duration-fast)]",
        "disabled:opacity-40 disabled:cursor-not-allowed",
        tone === "danger"
          ? "bg-danger-tint text-danger hover:text-danger-hover"
          : active
            ? "bg-surface text-ink-900"
            : "text-ink-500 hover:text-ink-900 hover:bg-surface/60",
      )}
    >
      {icon}
      {dot && (
        <span
          aria-hidden
          className={cn(
            "absolute top-2 right-2 w-1.5 h-1.5 rounded-full",
            dot === "danger" ? "bg-danger" : "bg-ok",
          )}
        />
      )}
      {/* WebKit 기본 title 툴팁은 지연되거나 누락될 수 있어 커스텀 지연 툴팁으로 대체한다. */}
      <span
        aria-hidden
        className={cn(
          "pointer-events-none absolute left-full ml-2.5 top-1/2 -translate-y-1/2 z-50 whitespace-nowrap",
          "rounded-[8px] px-2.5 py-1.5 text-sm font-semibold shadow-[var(--shadow-lift)]",
          "bg-ink-900 text-bg",
          "opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100",
          "transition-opacity duration-[var(--duration-fast)] group-hover:delay-300",
        )}
      >
        {label}
      </span>
    </button>
  );
}

/** 큰 창 왼쪽 80px 흰 바탕 아이콘 레일(우측 통관 헤어라인) + 우측 콘텐츠 영역. */
export function WindowShell({
  activeTab,
  locked,
  backedUp,
  agentConnected,
  vaultDot,
  hasUpdate,
  sending,
  railInert,
  onSelectTab,
  onToggleLock,
  children,
}: {
  activeTab: AppTab;
  locked: boolean;
  backedUp: boolean;
  agentConnected: boolean;
  vaultDot?: "ok" | "danger";
  hasUpdate: boolean;
  sending: boolean;
  railInert?: boolean;
  onSelectTab: (tab: AppTab) => void;
  onToggleLock: () => void;
  children: React.ReactNode;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const reducedMotion = useReducedMotion();

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [activeTab]);

  return (
    <div className="h-screen w-full flex bg-bg text-ink-900 overflow-hidden">
      {/* macOS 신호등(빨강 ~9pt · 노랑 중심 ~39pt · 초록 끝 ~70pt)과 80px 레일 좌우 대칭·단일 수직 축을 맞춘다. */}
      <nav
        aria-label={t("주요 탐색", "Main navigation")}
        inert={railInert ? true : undefined}
        className="relative z-20 h-screen w-20 shrink-0 bg-bg flex flex-col items-center gap-1.5 pt-[var(--window-top)] pb-4"
      >
        <span aria-hidden className="absolute right-0 top-0 bottom-0 w-px bg-line" />
        <RailButton
          icon={<Home size={18} />}
          label={t("홈", "Home")}
          active={activeTab === "home"}
          disabled={sending}
          onClick={() => onSelectTab("home")}
        />
        <RailButton
          icon={<VaultGlyph size={18} />}
          label={t("온체인 금고", "On-chain vault")}
          active={activeTab === "vault"}
          disabled={sending}
          dot={vaultDot}
          onClick={() => onSelectTab("vault")}
        />
        <RailButton
          icon={<Plug size={18} />}
          label={t("AI 연결", "Connect an AI")}
          active={activeTab === "connect"}
          disabled={sending}
          dot={agentConnected ? "ok" : undefined}
          onClick={() => onSelectTab("connect")}
        />
        <RailButton
          icon={<History size={18} />}
          label={t("거래 내역", "History")}
          active={activeTab === "history"}
          disabled={sending}
          onClick={() => onSelectTab("history")}
        />
        <RailButton
          icon={<Database size={18} />}
          label={t("x402 서비스", "x402 services")}
          active={activeTab === "services"}
          disabled={sending}
          onClick={() => onSelectTab("services")}
        />

        <div className="flex-1" />

        <RailButton
          icon={locked ? <ShieldAlert size={18} /> : <ShieldCheck size={18} />}
          label={
            locked
              ? t("긴급 잠금 해제", "Turn off emergency lock")
              : t("긴급 잠금 (모든 결제·송금 차단)", "Emergency lock (blocks all payments and transfers)")
          }
          tone={locked ? "danger" : "default"}
          onClick={onToggleLock}
        />
        <RailButton
          icon={<KeyRound size={18} />}
          label={t("복구 문구 백업", "Back up recovery phrase")}
          active={activeTab === "backup"}
          disabled={sending}
          dot={!backedUp ? "danger" : undefined}
          onClick={() => onSelectTab("backup")}
        />
        <RailButton
          icon={<HelpCircle size={18} />}
          label={t("도움말", "Help")}
          active={activeTab === "help"}
          disabled={sending}
          onClick={() => onSelectTab("help")}
        />
        <RailButton
          icon={<SettingsIcon size={18} />}
          label={t("설정", "Settings")}
          active={activeTab === "settings"}
          disabled={sending}
          dot={hasUpdate ? "ok" : undefined}
          onClick={() => onSelectTab("settings")}
        />
      </nav>

      <main className="flex-1 min-w-0 h-screen flex flex-col overflow-hidden bg-bg">
        <motion.div
          ref={scrollRef}
          key={activeTab}
          className="flex-1 min-w-0 min-h-0 flex flex-col overflow-y-auto"
          initial={reducedMotion ? false : { opacity: 0, y: 4 }}
          animate={{ opacity: 1, y: 0 }}
          transition={reducedMotion ? { duration: 0 } : { duration: 0.14, ease: [0.4, 0, 0.2, 1] }}
        >
          {children}
        </motion.div>
      </main>
    </div>
  );
}

/**
 * 하위 화면 공용 컨테이너.
 * 팝오버에서는 상단 닫기 헤더 + 세로 셸을 쓰고, 큰 창에서는 레일 우측 평평한 여백 위계를 적용한다.
 */
export function SubPageShell({
  icon,
  title,
  onClose,
  closeLabel,
  closeDisabled,
  wide,
  action,
  children,
}: {
  icon: React.ReactNode;
  title: string;
  action?: React.ReactNode;
  onClose?: () => void;
  closeLabel?: string;
  closeDisabled?: boolean;
  wide?: boolean;
  children: React.ReactNode;
}) {
  if (isWindow) {
    return (
      <div
        className={cn(
          "mx-auto w-full px-5 min-[640px]:px-10 pt-[calc(var(--window-top)-4px)] pb-14",
          wide ? "max-w-[860px]" : "max-w-[680px]",
        )}
      >
        <div className={cn("mx-auto w-full", wide ? "max-w-[780px]" : "max-w-[600px]")}>
          <header className="mb-8 flex items-center justify-between gap-4">
            <h1 className="flex items-center gap-2.5 text-lg font-semibold tracking-tight text-ink-900">
              <span className="text-ok">{icon}</span>
              {title}
            </h1>
            <span className="flex items-center gap-4">
              {action}
              {onClose && closeLabel && (
                <button
                  type="button"
                  onClick={onClose}
                  disabled={closeDisabled}
                  className="text-sm text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-40 disabled:pointer-events-none"
                >
                  {closeLabel}
                </button>
              )}
            </span>
          </header>
          {children}
        </div>
      </div>
    );
  }

  return (
    <main className={cn(shell, "justify-start gap-4")}>
      <header className="w-full max-w-md flex items-center justify-between text-sm text-ink-500">
        <span className="flex items-center gap-2 font-medium text-ink-900">
          <span className="text-ok">{icon}</span>
          {title}
        </span>
        <span className="flex items-center gap-4">
          {action}
          {onClose && (
            <button
              type="button"
              onClick={onClose}
              disabled={closeDisabled}
              className="text-sm text-ink-500 hover:text-ink-900 transition-colors disabled:opacity-40 disabled:pointer-events-none"
            >
              {closeLabel ?? t("닫기", "Close")}
            </button>
          )}
        </span>
      </header>
      <SealBanner />
      <div className="w-full max-w-md flex flex-col gap-4 pb-4">{children}</div>
    </main>
  );
}
