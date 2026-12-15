// 설정 화면 공용 컴포넌트·폼 유틸리티(섹션 틀, 토글 행, 단위 입력, 한도 그룹, 언어 선택).

import { useState, type ReactNode } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { chainFromId, isSupportedChainId, type ChainConfig } from "@/lib/chain";
import { fmtExact } from "@/lib/format";
import type { ChainLimits, Settings } from "@/lib/types";
import { cardBase, enter, inputBase, Switch } from "@/components/ui";
import { chooseLang, lang, t, type Lang } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

export const RPC_CUSTOM = "__custom__";

export type BoolSettingKey =
  | "lock_on_blur"
  | "notify_auto"
  | "notify_hide_amount"
  | "auto_trusted_only"
  | "agent_lookup";

// 공식 RPC 는 빈 문자열로 저장해 체인 전환 시 해당 체인의 기본 RPC 를 따르게 한다.
export function rpcPresets(chain: ChainConfig): { label: string; url: string }[] {
  return [
    { label: t(`${chain.name} 공식`, `${chain.name} official`), url: "" },
    { label: t("PublicNode (로그 없음 표방)", "PublicNode (claims no logs)"), url: chain.publicNode },
  ];
}

// 기본 RPC URL 이 명시된 기존 설정을 공식 프리셋("")으로 정규화한다.
export function presetUrl(rpc: string | undefined, chain: ChainConfig): string {
  return !rpc || rpc === chain.defaultRpc ? "" : rpc;
}

export const DEFAULT_CHAIN_LIMITS: ChainLimits = {
  single_usdc: "5",
  daily_usdc: "20",
  single_eth: "0.01",
  daily_eth: "0.05",
  auto_approve_usdc: "0",
};

export const LIMIT_FIELDS = [
  "single_usdc",
  "daily_usdc",
  "single_eth",
  "daily_eth",
  "auto_approve_usdc",
] as const;

export type LimitFieldKey = (typeof LIMIT_FIELDS)[number];

export function isLimitField(key: keyof Settings): key is LimitFieldKey {
  return (LIMIT_FIELDS as readonly string[]).includes(key);
}

/** 지정 체인의 한도 사본을 반환한다(없으면 활성 체인 미러 또는 기본 한도). */
export function limitsForChain(settings: Settings, chainId: number): ChainLimits {
  const normId = chainFromId(chainId).id;
  const found = settings.limits_by_chain?.[String(normId)];
  if (found) return { ...found };
  if (normId === chainFromId(settings.chain_id).id) {
    return {
      single_usdc: settings.single_usdc,
      daily_usdc: settings.daily_usdc,
      single_eth: settings.single_eth,
      daily_eth: settings.daily_eth,
      auto_approve_usdc: settings.auto_approve_usdc,
    };
  }
  return { ...DEFAULT_CHAIN_LIMITS };
}

// 지원 종료 체인이 저장돼 있으면 표시용으로 Base Sepolia 를 선택하고 체인별 한도 맵을 복사해 초기화한다.
export function normalizeForm(settings: Settings | null): Settings | null {
  if (!settings) return null;
  const normId = isSupportedChainId(settings.chain_id)
    ? settings.chain_id
    : chainFromId(settings.chain_id).id;
  const activeLimits = limitsForChain(settings, normId);
  const byChain: Record<string, ChainLimits> = {};
  if (settings.limits_by_chain) {
    for (const [k, v] of Object.entries(settings.limits_by_chain)) {
      byChain[k] = { ...v };
    }
  }
  byChain[String(normId)] = activeLimits;
  return {
    ...settings,
    chain_id: normId,
    ...activeLimits,
    limits_by_chain: byChain,
  };
}

export function Section({
  icon,
  title,
  badge,
  delay = 0,
  children,
}: {
  icon: ReactNode;
  title: string;
  badge?: string;
  delay?: number;
  children: ReactNode;
}) {
  return (
    <motion.section
      {...enter}
      transition={{ ...enter.transition, delay }}
      className={cn(!isWindow && cn(cardBase, "px-5 py-5"))}
    >
      <div className="flex items-center gap-2">
        {icon}
        <h2 className="text-md font-semibold tracking-tight text-ink-900">{title}</h2>
        {badge && <span className="ml-auto text-sm text-ink-500">{badge}</span>}
      </div>
      <div className="mt-3">{children}</div>
    </motion.section>
  );
}

/** 구분선 없이 여백과 색면 위계로만 행을 묶는 그룹 컨테이너. */
export function RowGroup({ children }: { children: ReactNode }) {
  return (
    <div
      className={cn(
        "mt-4 flex flex-col gap-1 p-1.5",
        isWindow ? "rounded-[var(--radius-card)] bg-surface" : "rounded-[var(--radius-control)] bg-bg",
      )}
    >
      {children}
    </div>
  );
}

export function ToggleRow({
  title,
  desc,
  checked,
  onToggle,
}: {
  title: string;
  desc: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <div className="flex items-center justify-between px-3.5 py-3">
      <div className="min-w-0 pr-3">
        <p className="text-md font-medium tracking-tight text-ink-900">{title}</p>
        <p className="mt-0.5 text-sm leading-snug text-ink-500">{desc}</p>
      </div>
      <Switch checked={checked} onToggle={onToggle} label={title} />
    </div>
  );
}

/** 언어 선택 행 — 앱 관리 필드이므로 선택 즉시 저장·리로드한다. */
export function LanguageRow({ dirty }: { dirty: boolean }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const current = lang();

  function pick(next: Lang) {
    if (next === current || busy || dirty) return;
    setBusy(true);
    setFailed(false);
    chooseLang(next).catch(() => {
      setBusy(false);
      setFailed(true);
    });
  }

  return (
    <div className="flex items-center justify-between px-3.5 py-3">
      <div className="min-w-0 pr-3">
        <p className="text-md font-medium tracking-tight text-ink-900">{t("언어", "Language")}</p>
        <p className={cn("mt-0.5 text-sm leading-snug", failed ? "text-danger" : "text-ink-500")}>
          {failed
            ? t("언어를 저장하지 못했어요. 그대로 뒀어요.", "Couldn't save the language, so nothing changed.")
            : dirty
              ? t(
                  "저장 안 한 변경이 있어요. 먼저 저장한 뒤에 바꿔주세요.",
                  "You have unsaved changes. Save them first, then switch.",
                )
              : t("고르면 창이 새 언어로 다시 열려요.", "Picking one reopens the window in that language.")}
        </p>
      </div>
      <div
        className={cn(
          "shrink-0 flex gap-1 p-1 rounded-[var(--radius-pill)]",
          isWindow ? "bg-bg" : "bg-surface",
        )}
      >
        {(
          [
            { code: "ko", label: "한국어" },
            { code: "en", label: "English" },
          ] as { code: Lang; label: string }[]
        ).map((o) => (
          <button
            key={o.code}
            type="button"
            onClick={() => pick(o.code)}
            aria-pressed={o.code === current}
            disabled={dirty}
            className={cn(
              "h-7 px-3 rounded-[var(--radius-pill)] text-sm tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              "disabled:opacity-40 disabled:cursor-not-allowed",
              o.code === current
                ? "bg-ok-tint text-ok font-medium"
                : "text-ink-500 hover:text-ink-900",
            )}
          >
            {o.label}
          </button>
        ))}
      </div>
    </div>
  );
}

export function UnitInput({
  label,
  unit,
  value,
  onChange,
  intOnly = false,
}: {
  label: string;
  unit: string;
  value: string;
  onChange: (v: string) => void;
  intOnly?: boolean;
}) {
  return (
    <label className="block">
      <span className="text-sm text-ink-500">{label}</span>
      <span className="relative block mt-1.5">
        <input
          value={value}
          onChange={(e) => onChange(e.target.value)}
          inputMode={intOnly ? "numeric" : "decimal"}
          className={cn(inputBase, "num text-md pr-14")}
        />
        <span
          aria-hidden
          className="pointer-events-none absolute right-3.5 top-1/2 -translate-y-1/2 text-sm text-ink-300"
        >
          {unit}
        </span>
      </span>
    </label>
  );
}

export function LimitGroup({
  token,
  single,
  daily,
  onSingle,
  onDaily,
  usedToday,
}: {
  token: string;
  single: string;
  daily: string;
  onSingle: (v: string) => void;
  onDaily: (v: string) => void;
  usedToday: string | undefined;
}) {
  const used = fmtExact(usedToday);
  return (
    <div
      className={cn(
        isWindow
          ? "rounded-[var(--radius-card)] bg-surface px-5 py-4"
          : "rounded-[var(--radius-control)] bg-bg px-4 py-4",
      )}
    >
      <div className="flex items-center justify-between">
        <span className="text-md font-medium tracking-tight text-ink-900">{token}</span>
        <span className="text-sm text-ink-500 num">
          {t(`오늘 ${used} 사용`, `${used} used today`)}
        </span>
      </div>
      <div className="mt-3 grid grid-cols-2 gap-3">
        <UnitInput
          label={t("단일 거래 한도", "Per payment")}
          unit={token}
          value={single}
          onChange={onSingle}
        />
        <UnitInput
          label={t("하루 누적 한도", "Per day")}
          unit={token}
          value={daily}
          onChange={onDaily}
        />
      </div>
    </div>
  );
}
