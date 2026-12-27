// 자율 결제 한도 모델(전역 동기화 · 별도 소액 상한 · 테스트넷 무제한 가드) 단일 정본 헬퍼.

import { CHAINS, chainFromId } from "./chain";
import { fmtExact, formatBaseUnits, parseBaseUnits } from "./format";
import { t } from "./i18n";
import type { ChainLimits, Settings } from "./types";

export type AutopayMode = {
  /** «자율 결제» 스위치 켜짐 여부. */
  enabled: boolean;
  /** «별도 소액 상한 두기» 펼침·사용 여부. */
  custom: boolean;
};

export type AutopayErrors = {
  section?: string;
  single?: string;
  daily?: string;
};

type AutoLimitView = {
  single_usdc?: string;
  daily_usdc?: string;
  auto_approve_usdc?: string;
  auto_daily_usdc?: string;
};

const USDC_DECIMALS = 6;

export function parseUsdc(v: string | undefined): bigint | null {
  return parseBaseUnits(v, USDC_DECIMALS);
}

export function isPositiveUsdc(v: string | undefined): boolean {
  const n = parseUsdc(v);
  return n !== null && n > 0n;
}

/** 전역 USDC 한도(1회 또는 하루)가 0(무제한)인지 판정한다. */
export function isGlobalUsdcUnlimited(
  single: string | undefined,
  daily: string | undefined,
): boolean {
  return parseUsdc(single) === 0n || parseUsdc(daily) === 0n;
}

/** 자율 결제 건당·하루 한도가 모두 0보다 큰 활성 상태인지 판정한다. */
export function isAutopayActive(
  autoSingle: string | undefined,
  autoDaily: string | undefined,
): boolean {
  return isPositiveUsdc(autoSingle) && isPositiveUsdc(autoDaily);
}

/** 구버전(v0.8) 자율 건당 한도만 있고 하루 한도가 0인 상태인지 판정한다. */
export function isLegacyHalfAutopay(
  autoSingle: string | undefined,
  autoDaily: string | undefined,
): boolean {
  const aSingle = parseUsdc(autoSingle);
  const aDaily = parseUsdc(autoDaily);
  return aSingle !== null && aSingle > 0n && (aDaily === null || aDaily === 0n);
}

/** 자율 결제 한도가 양수인 전역 USDC 한도와 수치상 일치하는지 판정한다. */
export function isAutopaySyncedToGlobal(lim: AutoLimitView): boolean {
  const gSingle = parseUsdc(lim.single_usdc);
  const gDaily = parseUsdc(lim.daily_usdc);
  const aSingle = parseUsdc(lim.auto_approve_usdc);
  const aDaily = parseUsdc(lim.auto_daily_usdc);
  return (
    gSingle !== null &&
    gSingle > 0n &&
    gDaily !== null &&
    gDaily > 0n &&
    aSingle === gSingle &&
    aDaily === gDaily
  );
}

/**
 * 홈 표시용 판정: 자율 결제가 켜져 있고 전역 USDC 한도보다 작은 별도 상한을 둔 사용자
 * (또는 전역이 무제한인 구버전 테스트넷 봉인)인지 반환한다.
 */
export function hasSeparateLowerAutoCap(lim: AutoLimitView): boolean {
  const aSingle = parseUsdc(lim.auto_approve_usdc);
  const aDaily = parseUsdc(lim.auto_daily_usdc);
  if (aSingle === null || aSingle <= 0n || aDaily === null || aDaily <= 0n) return false;
  const gSingle = parseUsdc(lim.single_usdc);
  const gDaily = parseUsdc(lim.daily_usdc);
  if (gSingle === null || gDaily === null) return false;
  if (gSingle === 0n || gDaily === 0n) return true;
  return aSingle < gSingle || aDaily < gDaily;
}

/** 체인의 저장 한도로부터 설정 UI의 자율 결제 스위치·별도 상한 펼침 초기 상태를 도출한다. */
export function deriveAutopayMode(lim: ChainLimits): AutopayMode {
  const enabled =
    isAutopayActive(lim.auto_approve_usdc, lim.auto_daily_usdc) ||
    isLegacyHalfAutopay(lim.auto_approve_usdc, lim.auto_daily_usdc);
  if (!enabled) return { enabled: false, custom: false };
  return { enabled: true, custom: !isAutopaySyncedToGlobal(lim) };
}

/** 전 지원 체인의 초기 자율 결제 UI 상태 맵을 만든다. */
export function deriveAutopayModes(
  settings: Settings | null,
  limitsFor: (s: Settings, chainId: number) => ChainLimits,
): Record<string, AutopayMode> {
  const out: Record<string, AutopayMode> = {};
  if (!settings) return out;
  for (const c of CHAINS) {
    out[String(c.id)] = deriveAutopayMode(limitsFor(settings, c.id));
  }
  const activeId = String(chainFromId(settings.chain_id).id);
  if (!out[activeId]) {
    out[activeId] = deriveAutopayMode(limitsFor(settings, settings.chain_id));
  }
  return out;
}

/** 설정 저장·인라인 표시용 자율 결제 한도 검증(테스트넷 무제한 가드 및 전역 초과 차단 포함). */
export function validateAutopayChain(
  lim: ChainLimits,
  mode: AutopayMode,
  testnet: boolean,
): AutopayErrors {
  if (!mode.enabled) return {};
  const gSingle = parseUsdc(lim.single_usdc);
  const gDaily = parseUsdc(lim.daily_usdc);

  if (gSingle === 0n || gDaily === 0n) {
    return {
      section: testnet
        ? t(
            "전역 USDC 한도가 무제한(0)일 때는 자율 결제를 켤 수 없습니다. 한도를 0보다 크게 정하거나 자율 결제를 꺼 주십시오.",
            "Autopay can't be enabled while global USDC limits are unlimited (0). Set limits above 0 or turn off autopay.",
          )
        : t(
            "메인넷에서는 USDC 한도를 0(무제한)으로 둘 수 없습니다.",
            "Mainnet doesn't allow 0 (unlimited) for USDC limits.",
          ),
    };
  }
  if (gSingle === null || gDaily === null) {
    return {
      section: t(
        "자율 결제를 쓰려면 전역 USDC 한도를 0보다 크게 입력해 주십시오.",
        "Enter global USDC limits above 0 to use autopay.",
      ),
    };
  }
  if (!mode.custom) {
    if (gDaily < gSingle) {
      return {
        section: t(
          "자율 결제를 켜려면 하루 USDC 한도가 1회 한도 이상이어야 합니다.",
          "The daily USDC limit must be at least the per-payment limit when autopay is on.",
        ),
      };
    }
    return {};
  }

  const errors: AutopayErrors = {};
  const aSingle = parseUsdc(lim.auto_approve_usdc);
  const aDaily = parseUsdc(lim.auto_daily_usdc);

  if (aSingle === null || aSingle === 0n) {
    errors.single = t(
      "별도 자율 1회 한도는 0보다 크게 입력해 주십시오.",
      "Enter a custom per-payment limit above 0.",
    );
  } else if (aSingle > gSingle) {
    errors.single = t(
      `전역 1회 한도(${fmtExact(lim.single_usdc)} USDC)를 넘길 수 없습니다.`,
      `Can't exceed your global per-payment limit (${fmtExact(lim.single_usdc)} USDC).`,
    );
  }

  if (aDaily === null || aDaily === 0n) {
    errors.daily = t(
      "별도 자율 하루 한도는 0보다 크게 입력해 주십시오.",
      "Enter a custom daily limit above 0.",
    );
  } else if (aDaily > gDaily) {
    errors.daily = t(
      `전역 하루 한도(${fmtExact(lim.daily_usdc)} USDC)를 넘길 수 없습니다.`,
      `Can't exceed your global daily limit (${fmtExact(lim.daily_usdc)} USDC).`,
    );
  } else if (aSingle !== null && aSingle > 0n && aDaily < aSingle) {
    errors.daily = t(
      "자율 하루 한도는 자율 1회 한도 이상이어야 합니다.",
      "The daily autopay limit must be at least the per-payment limit.",
    );
  }

  return errors;
}

export function firstAutopayError(err: AutopayErrors): string | null {
  return err.section ?? err.daily ?? err.single ?? null;
}

/**
 * 별도 자율 하루 상한의 실효 잔여액(전역 일일 잔여액과 자율 일일 잔여액 중 작은 값, 바닥 0).
 * 전역 한도가 무제한이거나 알 수 없을 때는 자율 일일 잔여액만 계산한다.
 */
export function effectiveAutoRemainingUsdc(
  autoDaily: string | undefined,
  autoSpent: string | undefined,
  globalDaily: string | undefined,
  globalSpent: string | undefined,
): string {
  const aCap = parseUsdc(autoDaily);
  const aUsed = parseUsdc(autoSpent);
  if (aCap === null || aUsed === null) return "—";
  let left = aCap > aUsed ? aCap - aUsed : 0n;
  const gCap = parseUsdc(globalDaily);
  const gUsed = parseUsdc(globalSpent);
  if (gCap !== null && gCap > 0n && gUsed !== null) {
    const gLeft = gCap > gUsed ? gCap - gUsed : 0n;
    if (gLeft < left) left = gLeft;
  }
  return fmtExact(formatBaseUnits(left, USDC_DECIMALS));
}
