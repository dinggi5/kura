// 프런트엔드 체인 설정과 활성 체인 컨텍스트.
// src-tauri/src/chain.rs · kura-mcp/src/chain.rs 와 체인 정의를 맞춰 유지한다.

import { createContext, useContext } from "react";

import { t } from "./i18n";

export interface ChainConfig {
  id: number;
  name: string;
  explorerName: string;
  explorerTx: string;
  defaultRpc: string;
  publicNode: string;
  testnet: boolean;
  /** 외부 거래소·Faucet 화면에서 선택해야 하는 공식 네트워크 표기명(앱 표시 이름과 다를 때 지정). */
  depositNetwork?: string;
  usdcFaucet?: string;
  gasFaucet?: string;
  erc8004: boolean;
}

export const BASE_SEPOLIA: ChainConfig = {
  id: 84532,
  name: t("Base 테스트넷", "Base Testnet"),
  explorerName: "BaseScan",
  explorerTx: "https://sepolia.basescan.org/tx/",
  defaultRpc: "https://sepolia.base.org",
  publicNode: "https://base-sepolia-rpc.publicnode.com",
  testnet: true,
  depositNetwork: "Base Sepolia",
  usdcFaucet: "https://faucet.circle.com",
  gasFaucet: "https://portal.cdp.coinbase.com/products/faucet",
  erc8004: true,
};

export const BASE_MAINNET: ChainConfig = {
  id: 8453,
  name: t("Base 메인넷", "Base mainnet"),
  explorerName: "BaseScan",
  explorerTx: "https://basescan.org/tx/",
  defaultRpc: "https://mainnet.base.org",
  publicNode: "https://base-rpc.publicnode.com",
  testnet: false,
  depositNetwork: "Base",
  erc8004: true,
};

/** 선택 가능한 체인 목록(메인넷이 기본). */
export const CHAINS: ChainConfig[] = [BASE_MAINNET, BASE_SEPOLIA];

/** 지원이 종료된 Arc 체인 ID 판별(기존 settings.json 안전 폴백 안내용). */
export function isLegacyArcChain(id: number | undefined): boolean {
  return id === 5042 || id === 5042002;
}

export function isSupportedChainId(id: number | undefined): boolean {
  return id !== undefined && CHAINS.some((c) => c.id === id);
}

/** chain_id → ChainConfig. 미로드(undefined)는 메인넷 기본값, 미지원 ID는 백엔드와 맞춰 Base Sepolia로 폴백한다. */
export function chainFromId(id: number | undefined): ChainConfig {
  if (id === undefined) return BASE_MAINNET;
  return CHAINS.find((c) => c.id === id) ?? BASE_SEPOLIA;
}

/** 지정 체인의 주소 탐색기 URL을 만든다. */
export function explorerAddrUrl(chain: ChainConfig, addr: string): string {
  return `${chain.explorerTx.replace(/\/tx\/$/, "/address/")}${addr}`;
}

const ChainContext = createContext<ChainConfig>(BASE_MAINNET);
export const ChainProvider = ChainContext.Provider;
export function useChain(): ChainConfig {
  return useContext(ChainContext);
}
