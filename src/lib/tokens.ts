// 홈 토큰 목록·토큰 추가 시트 공용 정의 — Base 메인넷 온체인 검증 완료 공식 스테이블코인 프리셋과 포맷터.
// 가짜 토큰 방지를 위해 Base 메인넷 공식 검증 계약 주소만 넣으며, Base Sepolia 테스트넷은 계약 주소 직접 입력만 제공한다.

import { BASE_MAINNET } from "./chain";
import { fmtAmount } from "./format";

/** src-tauri tokens::MAX_TOKENS 와 같게 둔다. */
export const MAX_TOKENS = 20;

export type TokenPreset = {
  symbol: string;
  name: string;
  address: string;
  decimals: number;
};

/** 기본 제공 토큰(제거 불가) — 홈 토큰 목록과 토큰 추가 시트 상단에 고정 표시한다. */
export const DEFAULT_TOKENS: readonly { symbol: string; name: string }[] = [
  { symbol: "ETH", name: "Ethereum" },
  { symbol: "USDC", name: "USD Coin" },
];

/** Base 메인넷 온체인 검증 완료 공식 스테이블코인 프리셋 목록(대표 토큰 USDT 우선). */
export const MAINNET_STABLE_PRESETS: readonly TokenPreset[] = [
  {
    symbol: "USDT",
    name: "Tether USD",
    address: "0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2",
    decimals: 6,
  },
  {
    symbol: "EURC",
    name: "Euro Coin",
    address: "0x60a3E35Cc302bFA44Cb288Bc5a4F316Fdb1adb42",
    decimals: 6,
  },
  {
    symbol: "DAI",
    name: "Dai Stablecoin",
    address: "0x50c5725949A6F0c72E6C4a641F24049A917DB0Cb",
    decimals: 18,
  },
];

/** EVM 계약 주소 대소문자 무시 비교. */
export function sameTokenAddress(a: string, b: string): boolean {
  return a.trim().toLowerCase() === b.trim().toLowerCase();
}

/** 체인·계약 주소·심볼이 Base 메인넷 공식 프리셋과 모두 일치하는지 판정해 심볼·로고 사칭을 막는다. */
export function isOfficialPresetToken(chainId: number, address: string, symbol: string): boolean {
  const sym = symbol.trim().toUpperCase();
  return (
    chainId === BASE_MAINNET.id &&
    MAINNET_STABLE_PRESETS.some((p) => sameTokenAddress(p.address, address) && p.symbol === sym)
  );
}

/** 흔한 사기 토큰은 아주 큰 수량을 뿌리므로, 자릿수가 잘려 단위를 잘못 읽지 않게 줄여 쓴다. */
export function fmtTokenAmount(s: string | null | undefined): string {
  if (s == null) return "—";
  const n = Number(s);
  if (!Number.isFinite(n)) return "—";
  if (n < 1e9) return fmtAmount(s, 4);
  if (n >= 1e15) return n.toExponential(2);
  return n.toLocaleString("en-US", { notation: "compact", maximumFractionDigits: 2 });
}
