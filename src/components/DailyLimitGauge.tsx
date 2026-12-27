// 홈 단일 «오늘 한도» 게이지 — 자율 상태 라벨 통합 및 별도 소액 상한 사용자 전용 1줄 잔여치 표시.

import {
  effectiveAutoRemainingUsdc,
  hasSeparateLowerAutoCap,
  isAutopayActive,
} from "@/lib/autopay";
import type { ChainConfig } from "@/lib/chain";
import { fmtExact } from "@/lib/format";
import { limitKind, remainingRatio, remainingUsdc } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import type { SessionStatus, Settings, SpendView } from "@/lib/types";
import { Gauge } from "./win";

export function DailyLimitGauge({
  chain,
  settings,
  spend,
  session,
  locked,
  compact = false,
}: {
  chain: ChainConfig;
  settings: Settings | null;
  spend: SpendView | null;
  session: SessionStatus;
  locked: boolean;
  compact?: boolean;
}) {
  const daily = settings?.daily_usdc?.trim() ?? "";
  const dailyKind = limitKind(settings?.daily_usdc);
  const mainnetUnlimitedBlocked = !chain.testnet && dailyKind === "unlimited";
  const spent = spend?.usdc;

  const hasAuto = isAutopayActive(session.auto_limit, session.auto_daily_limit);
  const autoConfigured = hasAuto || Boolean(session.verification_required);

  const statusInfo =
    settings === null && !autoConfigured && !session.daily_limit_required
      ? null
      : autoConfigured
        ? locked
          ? { label: t("자율 멈춤", "Autopay paused"), active: false }
          : session.unlocked && hasAuto
            ? { label: t("자율 켜짐", "Autopay on"), active: true }
            : { label: t("자율 잠김", "Autopay locked"), active: false }
        : session.daily_limit_required
          ? {
              label: locked
                ? t("자율 멈춤", "Autopay paused")
                : t("자율 한도 필요", "Autopay needs limit"),
              active: false,
            }
          : { label: t("자율 꺼짐", "Autopay off"), active: false };

  const separateCap =
    hasAuto &&
    hasSeparateLowerAutoCap({
      single_usdc: settings?.single_usdc,
      daily_usdc: settings?.daily_usdc,
      auto_approve_usdc: session.auto_limit,
      auto_daily_usdc: session.auto_daily_limit,
    });

  const autoRem = separateCap
    ? effectiveAutoRemainingUsdc(
        session.auto_daily_limit,
        session.auto_spent_today,
        dailyKind === "set" ? daily : undefined,
        spent,
      )
    : null;

  return (
    <div className="min-w-0">
      <Gauge
        title={t("오늘 한도", "Today's limit")}
        status={
          statusInfo && (
            <span className={statusInfo.active ? "text-ok font-medium" : "text-ink-500"}>
              {statusInfo.label}
            </span>
          )
        }
        total={
          mainnetUnlimitedBlocked
            ? ""
            : dailyKind === "set"
              ? `${fmtExact(daily)} USDC`
              : dailyKind === "unlimited"
                ? t("없음", "none")
                : ""
        }
        value={
          dailyKind === "loading"
            ? "—"
            : dailyKind === "unknown"
              ? t("한도 못 읽음 · 결제 막힘", "Limit unreadable · blocked")
              : mainnetUnlimitedBlocked
                ? t("메인넷 무제한 불가 · 결제 막힘", "Unlimited not allowed on mainnet · blocked")
                : dailyKind === "unlimited"
                  ? t("한도 없음", "No daily limit")
                  : spent == null
                    ? "—"
                    : t(`${remainingUsdc(daily, spent)} USDC 남음`, `${remainingUsdc(daily, spent)} USDC left`)
        }
        fill={dailyKind === "set" && spent != null ? remainingRatio(daily, spent) : 0}
        warn={dailyKind === "unknown" || mainnetUnlimitedBlocked}
        track={dailyKind === "set" && spent != null}
        compact={compact}
      />
      {separateCap && (
        <p className="mt-2 text-sm text-ink-500 num truncate">
          {locked
            ? t("별도 자율 상한 · 긴급 잠금 중", "Custom autopay cap · paused")
            : t(
                `별도 자율 상한 · 오늘 ${autoRem}/${fmtExact(session.auto_daily_limit)} USDC 남음 · 1회 ${fmtExact(session.auto_limit)}`,
                `Custom autopay cap · ${autoRem}/${fmtExact(session.auto_daily_limit)} USDC left · ${fmtExact(session.auto_limit)}/tx`,
              )}
        </p>
      )}
    </div>
  );
}
