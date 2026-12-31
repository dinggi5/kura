// 온체인 금고 순수 도메인 계산·검증 코어(React·Tauri·DOM 비의존).
// 경계 검증, 상태 머신 전이, 30초 미리보기 만료, 에러 코드 해석을 단일 진실 공급원으로 묶는다.

import type {
  VaultErrorCode,
  VaultLoadState,
  VaultPolicyInput,
  VaultPolicyView,
  VaultPreview,
  VaultStatus,
} from "./vaultTypes";

export const MAX_PERIOD_DURATION_SECS = 365 * 86_400;
export const VAULT_PREVIEW_TTL_MS = 30_000;
const MAX_U128 = (1n << 128n) - 1n;
const MAX_U256 = (1n << 256n) - 1n;

const KNOWN_CODES: ReadonlySet<VaultErrorCode> = new Set([
  "VAULT_UNAVAILABLE",
  "FACTORY_MISMATCH",
  "NOT_KURA_VAULT",
  "VAULT_TOKEN_MISMATCH",
  "VAULT_NOT_CONNECTED",
  "NOT_OWNER",
  "NOT_SPENDER",
  "VAULT_PAUSED",
  "ALREADY_PAUSED",
  "NOT_PAUSED",
  "SESSION_EXPIRED",
  "EXCEEDS_PER_TX_LIMIT",
  "EXCEEDS_PERIOD_LIMIT",
  "ALREADY_DEPLOYED",
  "ETH_BALANCE",
  "USDC_BALANCE",
  "VAULT_ETH_BALANCE",
  "INVALID_DESTINATION",
  "INVALID_LIMITS",
  "INVALID_PERIOD_DURATION",
  "INVALID_EXPIRY",
  "INVALID_ADDRESS",
  "INVALID_AMOUNT",
  "ZERO_AMOUNT",
  "INVALID_TOKEN",
  "TOKEN_CODE",
  "VAULT_PREDICTION",
  "REVIEW_CHANGED",
  "FEE_EXCEEDED",
  "EXTERNAL_OWNER_CONFIRMATION_REQUIRED",
  "STORAGE_CORRUPT",
]);

/** 백엔드 오류 문자열에서 고정 금고 오류 코드를 추출한다. */
export function parseVaultErrorCode(raw: string): VaultErrorCode {
  if (!raw) return "UNKNOWN";
  if (raw.includes("EXTERNAL_OWNER_CONFIRMATION_REQUIRED")) {
    return "EXTERNAL_OWNER_CONFIRMATION_REQUIRED";
  }
  if (raw.includes("REVIEW_CHANGED")) return "REVIEW_CHANGED";
  if (raw.includes("FEE_EXCEEDED")) return "FEE_EXCEEDED";
  if (
    raw.includes("금고 연결 정보를 읽지 못했습니다") ||
    raw.includes("Couldn't read the vault connection data")
  ) {
    return "STORAGE_CORRUPT";
  }
  const paren = /\(([A-Z0-9_]+)\)\s*$/.exec(raw.trim());
  if (paren && KNOWN_CODES.has(paren[1] as VaultErrorCode)) {
    return paren[1] as VaultErrorCode;
  }
  const trimmed = raw.trim();
  if (KNOWN_CODES.has(trimmed as VaultErrorCode)) {
    return trimmed as VaultErrorCode;
  }
  return "UNKNOWN";
}

/** 로컬 `vault.json` 연결 기록을 해제해 자가 복구할 수 있는 오류인지 판정한다. */
export function canDisconnectOnVaultError(code: VaultErrorCode): boolean {
  return (
    code === "FACTORY_MISMATCH" ||
    code === "VAULT_UNAVAILABLE" ||
    code === "NOT_KURA_VAULT" ||
    code === "VAULT_TOKEN_MISMATCH"
  );
}

/** 백엔드 `VaultStatus` 응답을 UI 상태 머신으로 변환한다. */
export function vaultStatusToLoadState(status: VaultStatus): VaultLoadState {
  if (status.vault) {
    return {
      kind: "connected",
      chainId: status.chainId,
      factoryAddress: status.factoryAddress ?? status.vault.factory,
      vault: status.vault,
    };
  }
  if (status.pendingDeploy) {
    return {
      kind: "pending_deploy",
      chainId: status.chainId,
      factoryAddress: status.factoryAddress ?? status.pendingDeploy.factory,
      pending: status.pendingDeploy,
    };
  }
  if (!status.factoryAvailable || !status.factoryAddress) {
    return { kind: "unavailable", chainId: status.chainId };
  }
  return {
    kind: "disconnected",
    chainId: status.chainId,
    factoryAddress: status.factoryAddress,
  };
}

/** 30초 미리보기 토큰 TTL 만료 여부(클라이언트 시계 역행 방어 포함). */
export function vaultPreviewExpired(
  preview: Pick<VaultPreview, "checkedAt">,
  nowMs = Date.now(),
): boolean {
  const age = nowMs - preview.checkedAt * 1000;
  return !Number.isFinite(age) || age < -5_000 || age >= VAULT_PREVIEW_TTL_MS;
}

export type VaultExecFail = { msg: string; unknownHash: string | null };

/** `execute_vault_action` 오류(`ManualSendError` 또는 문자열)를 정규화한다. */
export function asVaultExecFail(e: unknown): VaultExecFail {
  if (e && typeof e === "object" && "msg" in e) {
    const f = e as Partial<VaultExecFail>;
    return {
      msg: String(f.msg),
      unknownHash: typeof f.unknownHash === "string" ? f.unknownHash : null,
    };
  }
  return { msg: String(e), unknownHash: null };
}

export function isValidEvmAddress(raw: string): boolean {
  const s = raw.trim();
  return /^0x[0-9a-fA-F]{40}$/.test(s) && !/^0x0{40}$/i.test(s);
}

export function isValidVaultSalt(raw: string): boolean {
  return /^0x[0-9a-fA-F]{64}$/.test(raw.trim());
}

/** 0 이상 십진 문자열을 토큰 decimals 기준 BigInt base unit 으로 변환한다. */
export function parseNonNegDecimalUnits(raw: string, decimals: number): bigint | null {
  const s = raw.trim();
  const m = /^(\d*)(?:\.(\d*))?$/.exec(s);
  if (!m || (m[1] === "" && !m[2])) return null;
  const whole = m[1] || "0";
  const fracTrimmed = (m[2] ?? "").replace(/0+$/, "");
  if (fracTrimmed.length > decimals) return null;
  try {
    return BigInt(whole + fracTrimmed.padEnd(decimals, "0"));
  } catch {
    return null;
  }
}

export function isPositiveDecimalUnits(raw: string, decimals: number): boolean {
  const units = parseNonNegDecimalUnits(raw, decimals);
  return units !== null && units > 0n && units <= MAX_U256;
}

/** 임의 ERC-20 최소 단위 정수 문자열 검증(양의 정수, 78자리 이내, uint256 이내). */
export function isValidPositiveRawUnits(raw: string): boolean {
  const s = raw.trim();
  if (!/^\d{1,78}$/.test(s)) return false;
  try {
    const v = BigInt(s);
    return v > 0n && v <= MAX_U256;
  } catch {
    return false;
  }
}

/** 온체인 `KuraVault`와 동일 규칙(`nowSecs > validUntil`)으로 만료 여부를 판정한다. */
export function isVaultPolicyExpired(
  policy: Pick<VaultPolicyView, "validUntil" | "isUnlimitedExpiry">,
  nowSecs: number,
): boolean {
  return !policy.isUnlimitedExpiry && policy.validUntil !== null && nowSecs > policy.validUntil;
}

export type PolicyFieldErrorCode =
  | "invalid_address"
  | "self_destination"
  | "invalid_limit"
  | "exceeds_period"
  | "invalid_duration"
  | "invalid_expiry";

export type PolicyDraft = {
  spender: string;
  destination: string;
  perTxLimitUsdc: string;
  periodLimitUsdc: string;
  periodDurationSecs: number;
  validUntil: number | null;
};

export type PolicyValidationResult =
  | { ok: true; policy: VaultPolicyInput }
  | { ok: false; errors: Partial<Record<keyof PolicyDraft, PolicyFieldErrorCode>> };

/** 생성·정책 수정 입력을 백엔드 `parse_policy` 규칙과 동일하게 검증한다. */
export function validatePolicyDraft(
  draft: PolicyDraft,
  vaultAddress?: string,
  nowSecs?: number,
): PolicyValidationResult {
  const errors: Partial<Record<keyof PolicyDraft, PolicyFieldErrorCode>> = {};
  const spender = draft.spender.trim();
  const destination = draft.destination.trim();
  if (!isValidEvmAddress(spender)) errors.spender = "invalid_address";
  if (!isValidEvmAddress(destination)) {
    errors.destination = "invalid_address";
  } else if (vaultAddress && destination.toLowerCase() === vaultAddress.trim().toLowerCase()) {
    errors.destination = "self_destination";
  }

  const perTx = parseNonNegDecimalUnits(draft.perTxLimitUsdc, 6);
  const period = parseNonNegDecimalUnits(draft.periodLimitUsdc, 6);
  if (perTx === null || perTx > MAX_U128) errors.perTxLimitUsdc = "invalid_limit";
  if (period === null || period > MAX_U128) errors.periodLimitUsdc = "invalid_limit";
  if (perTx !== null && period !== null && perTx <= MAX_U128 && period <= MAX_U128 && perTx > period) {
    errors.perTxLimitUsdc = "exceeds_period";
  }

  const dur = draft.periodDurationSecs;
  if (!Number.isSafeInteger(dur) || dur < 1 || dur > MAX_PERIOD_DURATION_SECS) {
    errors.periodDurationSecs = "invalid_duration";
  }

  const expiry = draft.validUntil;
  if (expiry !== null) {
    if (!Number.isSafeInteger(expiry) || expiry <= 0 || (nowSecs !== undefined && expiry <= nowSecs)) {
      errors.validUntil = "invalid_expiry";
    }
  }

  if (Object.keys(errors).length > 0) return { ok: false, errors };
  return {
    ok: true,
    policy: {
      spender,
      destination,
      perTxLimitUsdc: draft.perTxLimitUsdc.trim(),
      periodLimitUsdc: draft.periodLimitUsdc.trim(),
      periodDurationSecs: dur,
      validUntil: expiry,
    },
  };
}

/** 32바이트 무작위 CREATE2 salt(`0x` + 64 hex)를 생성한다. */
export function generateVaultSalt(
  fillRandom: (buf: Uint8Array) => Uint8Array = (buf) => globalThis.crypto.getRandomValues(buf),
): string {
  const bytes = fillRandom(new Uint8Array(32));
  let hex = "0x";
  for (const b of bytes) hex += b.toString(16).padStart(2, "0");
  return hex;
}

/** 기간(초)을 단위 분해한다(UI 다국어 포맷 입력용). */
export function decomposeDurationSecs(secs: number): { value: number; unit: "day" | "hour" | "min" | "sec" } {
  if (secs > 0 && secs % 86_400 === 0) return { value: secs / 86_400, unit: "day" };
  if (secs > 0 && secs % 3_600 === 0) return { value: secs / 3_600, unit: "hour" };
  if (secs > 0 && secs % 60 === 0) return { value: secs / 60, unit: "min" };
  return { value: secs, unit: "sec" };
}
