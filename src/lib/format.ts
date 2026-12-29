// 표시용 포맷 헬퍼 + 공용 상수.

import { locale, t } from "./i18n";

/** 결제 승인 대기 시간(초, 백엔드·MCP 와 일치). */
export const PAYMENT_TTL = 300;

export function secsLeft(created: number): number {
  const now = Math.floor(Date.now() / 1000);
  return Math.max(0, created + PAYMENT_TTL - now);
}

export function fmtCountdown(s: number): string {
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function accountName(a: { index: number; label: string }): string {
  return a.label || t(`계정 ${a.index + 1}`, `Account ${a.index + 1}`);
}

export function shortenAddress(addr: string): string {
  if (!addr || addr.length < 12) return addr;
  return `${addr.slice(0, 6)}…${addr.slice(-4)}`;
}

export function fmtAmount(s: string | undefined, maxFrac: number, minFrac = 0): string {
  if (s == null || s.trim() === "") return "—";
  const n = Number(s);
  if (!Number.isFinite(n)) return "—";
  return n.toLocaleString("en-US", {
    maximumFractionDigits: maxFrac,
    minimumFractionDigits: minFrac,
  });
}

/** 승인·보내기 금액용 무반올림 십진 포맷터(Number 변환 시 정밀도 손실 방지). */
export function fmtExact(s: string | undefined): string {
  if (s == null) return "—";
  const m = /^(\d*)(?:\.(\d*))?$/.exec(s.trim());
  if (!m || (m[1] === "" && !m[2])) return s.trim() || "—";
  const int = (m[1] || "0").replace(/^0+(?=\d)/, "").replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const frac = (m[2] ?? "").replace(/0+$/, "");
  return frac ? `${int}.${frac}` : int;
}

/**
 * 십진 문자열을 토큰 decimals 기준 BigInt base unit 으로 변환한다(부동소수 정밀도 손실 방지).
 * 음수·비숫자·토큰 자릿수 초과 소수(끝 0 제외)는 null 을 반환해 백엔드 검증과 일치시킨다.
 */
export function parseBaseUnits(decimal: string | undefined, decimals: number): bigint | null {
  if (decimal == null) return null;
  const s = decimal.trim();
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

/** 부호 있는 BigInt base unit 을 반올림 없는 십진 문자열로 변환한다. */
export function formatBaseUnits(value: bigint | string, decimals: number): string {
  if (typeof value === "string" && !/^[+-]?\d+$/.test(value)) return "—";
  const units = BigInt(value);
  const neg = units < 0n;
  const abs = neg ? -units : units;
  if (decimals === 0) return (neg ? "-" : "") + abs.toString();
  const raw = abs.toString().padStart(decimals + 1, "0");
  const whole = raw.slice(0, -decimals);
  const frac = raw.slice(-decimals).replace(/0+$/, "");
  return `${neg ? "-" : ""}${frac ? `${whole}.${frac}` : whole}`;
}

export function isAddressLike(s: string): boolean {
  return /^0x[0-9a-f]{40}$/i.test(s.trim()) && !/^0x0{40}$/i.test(s.trim());
}

export function fmtRelTime(ts: number): string {
  const diff = Date.now() / 1000 - ts;
  const n = (v: number) => Math.floor(v);
  if (diff < 60) return t("방금", "just now");
  if (diff < 3600) return t(`${n(diff / 60)}분 전`, `${n(diff / 60)}m ago`);
  if (diff < 86400) return t(`${n(diff / 3600)}시간 전`, `${n(diff / 3600)}h ago`);
  if (diff < 7 * 86400) return t(`${n(diff / 86400)}일 전`, `${n(diff / 86400)}d ago`);
  return new Date(ts * 1000).toLocaleDateString(locale(), { month: "short", day: "numeric" });
}
