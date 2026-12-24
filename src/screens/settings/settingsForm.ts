// 설정 폼 유틸리티 — RPC 프리셋, 체인별 한도 정규화, 토글 칸 이름.

import { chainFromId, isSupportedChainId, type ChainConfig } from "@/lib/chain";
import type { ChainLimits, Settings } from "@/lib/types";
import { t } from "@/lib/i18n";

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
  auto_daily_usdc: "0",
};

export const LIMIT_FIELDS = [
  "single_usdc",
  "daily_usdc",
  "single_eth",
  "daily_eth",
  "auto_approve_usdc",
  "auto_daily_usdc",
] as const;

export type LimitFieldKey = (typeof LIMIT_FIELDS)[number];

export function isLimitField(key: keyof Settings): key is LimitFieldKey {
  return (LIMIT_FIELDS as readonly string[]).includes(key);
}

/** 지정 체인의 한도 사본을 반환한다(없으면 활성 체인 미러 또는 기본 한도). */
export function limitsForChain(settings: Settings, chainId: number): ChainLimits {
  const normId = chainFromId(chainId).id;
  const found = settings.limits_by_chain?.[String(normId)];
  if (found) return { ...DEFAULT_CHAIN_LIMITS, ...found };
  if (normId === chainFromId(settings.chain_id).id) {
    return {
      single_usdc: settings.single_usdc,
      daily_usdc: settings.daily_usdc,
      single_eth: settings.single_eth,
      daily_eth: settings.daily_eth,
      auto_approve_usdc: settings.auto_approve_usdc,
      auto_daily_usdc: settings.auto_daily_usdc ?? "0",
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
