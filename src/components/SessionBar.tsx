// 자율 결제 세션 — 메인 화면 상태 바 + 잠금 해제 모달.

import { useState } from "react";
import { motion } from "framer-motion";
import { Clock, Loader2, Unlock, Zap } from "lucide-react";
import { hasSeparateLowerAutoCap, isPositiveUsdc } from "@/lib/autopay";
import { cn } from "@/lib/cn";
import { fmtCountdown, fmtExact } from "@/lib/format";
import type { SessionStatus, Settings } from "@/lib/types";
import { enter, modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus, PwInput } from "@/components/ui";
import { t } from "@/lib/i18n";

/** 자율 결제 한도가 설정돼 있을 때 표시하는 상태 바와 잠금 해제 제어. */
export function SessionBar({
  session,
  settings,
  onUnlock,
  onLock,
  onOpenSettings,
}: {
  session: SessionStatus;
  settings?: Settings | null;
  onUnlock: () => void;
  onLock: () => void;
  onOpenSettings?: () => void;
}) {
  // 소액 한도가 반올림으로 왜곡되지 않도록 그대로 표시한다.
  const limit = fmtExact(session.auto_limit);
  const daily = fmtExact(session.auto_daily_limit);
  const spent = fmtExact(session.auto_spent_today);
  const hasPerTx = isPositiveUsdc(session.auto_limit);
  const hasDaily = isPositiveUsdc(session.auto_daily_limit);
  const active = hasPerTx && hasDaily;
  const needsDaily = Boolean(session.daily_limit_required) || (hasPerTx && !hasDaily && !session.verification_required);
  const separateCap =
    active &&
    hasSeparateLowerAutoCap({
      single_usdc: settings?.single_usdc,
      daily_usdc: settings?.daily_usdc,
      auto_approve_usdc: session.auto_limit,
      auto_daily_usdc: session.auto_daily_limit,
    });

  if (session.unlocked) {
    return (
      <motion.div
        {...enter}
        className={cn(
          "w-full flex items-center gap-3 px-4 py-3 rounded-[var(--radius-card)]",
          active ? "bg-ok-tint" : "bg-surface",
        )}
      >
        <Zap size={16} className={cn("shrink-0", active ? "text-ok" : "text-ink-300")} />
        <div className="flex-1 min-w-0">
          <p className={cn(
            "text-sm leading-snug tracking-tight",
            active ? "font-medium text-ink-900" : "text-ink-700",
          )}>
            {active ? (
              separateCap
                ? t(
                    <>
                      자율 결제 켜짐 · 별도 상한 1회 <span className="num">{limit}</span> · 하루{" "}
                      <span className="num">{spent}/{daily}</span> USDC
                    </>,
                    <>
                      Autopay on · custom cap <span className="num">{limit}</span>/tx ·{" "}
                      <span className="num">{spent}/{daily}</span> USDC today
                    </>,
                  )
                : t(
                    "자율 결제 켜짐 · 결제 한도 내 자동 승인",
                    "Autopay on · auto-approving within payment limits",
                  )
            ) : needsDaily ? t(
              "자율 결제 하루 한도가 설정되지 않아 멈춰 있습니다. 설정에서 하루 한도를 정해 주십시오.",
              "Autopay is paused because no daily autopay limit is set. Set one in Settings.",
            ) : t(
              "세션 열림 · 전역 자율 결제 꺼짐",
              "Session unlocked · global autopay off",
            )}
          </p>
          {session.remaining_secs > 0 && (
            <p className="mt-0.5 flex items-center gap-1 text-sm text-ink-500">
              <Clock size={11} />
              {t(
                <>
                  <span className="num">{fmtCountdown(session.remaining_secs)}</span> 후 자동 잠금
                </>,
                <>
                  Locks in <span className="num">{fmtCountdown(session.remaining_secs)}</span>
                </>,
              )}
            </p>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {needsDaily && onOpenSettings && (
            <button
              type="button"
              onClick={onOpenSettings}
              className={cn(
                "h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
                "bg-bg text-ink-700 hover:bg-surface-hover",
                "transition-colors duration-[var(--duration-base)]",
              )}
            >
              {t("설정", "Settings")}
            </button>
          )}
          <button
            type="button"
            onClick={onLock}
            className={cn(
              "h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
              "bg-bg text-ink-700 hover:bg-surface-hover",
              "transition-colors duration-[var(--duration-base)]",
            )}
          >
            {t("잠그기", "Lock")}
          </button>
        </div>
      </motion.div>
    );
  }

  return (
    <motion.div
      {...enter}
      className="w-full flex items-center gap-3 px-4 py-3 rounded-[var(--radius-card)] bg-surface"
    >
      <Zap size={16} className="shrink-0 text-ink-300" />
      <p className="flex-1 min-w-0 text-sm leading-snug text-ink-500">
        {session.verification_required ? t(
          "지갑을 확인하면 설정한 한도 내에서 자율 결제를 시작합니다.",
          "Verify your wallet to start autopay within your saved limit.",
        ) : needsDaily ? t(
          "자율 결제 하루 한도가 설정되지 않아 멈춰 있습니다. 설정에서 하루 한도를 정해 주십시오.",
          "Autopay is paused because no daily autopay limit is set. Set one in Settings.",
        ) : separateCap ? t(
          <>
            자율 결제 잠김 — 해제하면 별도 상한(1회 <span className="num">{limit}</span> · 하루{" "}
            <span className="num">{daily}</span> USDC)까지 AI가 비밀번호 없이 결제합니다.
          </>,
          <>
            Autopay is locked — unlock it and AI can pay up to your custom cap (
            <span className="num">{limit}</span>/tx · <span className="num">{daily}</span> USDC/day) without your password.
          </>,
        ) : t(
          "자율 결제 잠김 — 해제하면 결제 한도 내에서 AI가 비밀번호 없이 결제합니다.",
          "Autopay is locked — unlock it and AI can pay within your limits without your password.",
        )}
      </p>
      {needsDaily ? onOpenSettings && (
        <button
          type="button"
          onClick={onOpenSettings}
          className={cn(
            "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
            "bg-bg text-ink-700 hover:bg-surface-hover",
            "transition-colors duration-[var(--duration-base)]",
          )}
        >
          {t("설정", "Settings")}
        </button>
      ) : (
        <button
          type="button"
          onClick={onUnlock}
          className={cn(
            "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight inline-flex items-center gap-1.5",
            "bg-ok text-ok-fg hover:bg-ok-hover",
            "transition-colors duration-[var(--duration-base)]",
          )}
        >
          <Unlock size={12} />
          {session.verification_required ? t("지갑 확인", "Verify wallet") : t("잠금 해제", "Unlock")}
        </button>
      )}
    </motion.div>
  );
}

export function UnlockSessionModal({
  session,
  onUnlock,
  onClose,
}: {
  session: SessionStatus;
  onUnlock: (password: string) => Promise<void>;
  onClose: () => void;
}) {
  const { auto_limit: autoLimit, auto_daily_limit: autoDaily, verification_required: verify } = session;
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const dialogRef = useDialogFocus(() => {
    if (!busy) onClose();
  });

  async function submit() {
    if (!pw || busy) return;
    setBusy(true);
    setError(null);
    setPw("");
    try {
      await onUnlock(pw);
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      className={modalOverlay}
    >
      <motion.section
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t("자율 결제 잠금 해제", "Unlock autopay")}
        initial={{ scale: 0.96, opacity: 0, y: 10 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        className={cn(modalCard, "px-7 py-7 outline-none")}
      >
        <span className="flex items-center gap-1.5 text-sm font-medium text-ok">
          <Zap size={14} />
          {t("자율 결제 잠금 해제", "Unlock autopay")}
        </span>
        <p className="mt-4 text-md leading-relaxed text-ink-700">
          {verify ? t(
            "비밀번호로 지갑과 저장된 설정을 확인하고 자율 결제를 시작합니다. 이후 AI는 설정한 한도까지 비밀번호 없이 결제할 수 있습니다.",
            "Your password verifies your wallet and saved settings, then starts autopay. AI can then pay up to your limit without your password.",
          ) : t(
            <>
              비밀번호를 한 번 입력하면, 건당 <span className="num font-medium text-ink-900">{fmtExact(autoLimit)}</span>{" "}
              USDC · 하루 <span className="num font-medium text-ink-900">{fmtExact(autoDaily)}</span> USDC 이하의
              허용된 AI 결제를 비밀번호 없이 자동 승인합니다.
            </>,
            <>
              Enter your password once, and allowed AI payments up to{" "}
              <span className="num font-medium text-ink-900">{fmtExact(autoLimit)}</span> USDC/tx and{" "}
              <span className="num font-medium text-ink-900">{fmtExact(autoDaily)}</span> USDC/day go through
              without asking again.
            </>,
          )}
        </p>
        <p className="mt-2.5 flex items-center gap-1.5 text-sm text-ink-500">
          <Clock size={12} className="shrink-0 text-ink-300" />
          {t(
            "앱을 종료하거나 긴급 잠금을 켜거나 유휴 시간이 지나면 다시 잠깁니다.",
            "It locks again when you quit the app, hit emergency lock, or leave it idle.",
          )}
        </p>

        <fieldset disabled={busy} className="mt-5">
          <PwInput
            value={pw}
            onChange={setPw}
            placeholder={t("비밀번호로 잠금 해제", "Password to unlock")}
            autoFocus
            onEnter={submit}
          />
        </fieldset>

        {error && <p className="mt-3 text-sm text-danger font-mono break-all">{error}</p>}

        <div className="mt-5 grid grid-cols-[1fr_1.8fr] gap-2.5">
          <button type="button" onClick={onClose} disabled={busy} className={cn(secondaryBtn, "w-full h-11")}>
            {t("취소", "Cancel")}
          </button>
          <button type="button" onClick={submit} disabled={!pw || busy} className={primaryBtn}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : <Unlock size={15} />}
            {verify ? t("확인하고 잠금 해제", "Verify and unlock") : t("잠금 해제", "Unlock")}
          </button>
        </div>
      </motion.section>
    </motion.div>
  );
}
