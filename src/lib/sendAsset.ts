// 보내기 화면이 고를 수 있는 자산. 등록 토큰은 기호가 겹칠 수 있어 계약 주소로 구분한다.

import { sameTokenAddress } from "./tokens";
import type { TokenBalance } from "./types";

export type SendAsset = {
  symbol: string;
  decimals: number;
  /** 등록 토큰의 계약 주소. USDC·ETH 는 null. */
  address: string | null;
};

export const BUILTIN_ASSETS: Record<"USDC" | "ETH", SendAsset> = {
  USDC: { symbol: "USDC", decimals: 6, address: null },
  ETH: { symbol: "ETH", decimals: 18, address: null },
};

export function tokenAsset(tok: TokenBalance): SendAsset {
  return { symbol: tok.symbol, decimals: tok.decimals, address: tok.address };
}

/** 고른 토큰의 현재 목록 항목. 기호나 자릿수가 달라졌으면 다른 토큰으로 본다. */
export function listedToken(
  asset: SendAsset,
  tokens: TokenBalance[] | undefined,
): TokenBalance | undefined {
  const address = asset.address;
  if (address === null) return undefined;
  return tokens?.find((tok) =>
    sameTokenAddress(tok.address, address) &&
    tok.symbol === asset.symbol && tok.decimals === asset.decimals);
}

/** 보내는 도중 홈에서 지운 토큰인지 판정한다. 목록을 아직 읽지 못했으면 지운 것으로 보지 않는다. */
export function tokenRemoved(asset: SendAsset, tokens: TokenBalance[] | undefined): boolean {
  return asset.address !== null && tokens !== undefined && !listedToken(asset, tokens);
}
