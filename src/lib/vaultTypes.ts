// 온체인 금고(KuraVault) 백엔드 커맨드 공유 타입 및 프런트 상태 머신.
// Rust `src-tauri/src/vault/mod.rs`의 serde 직렬화(camelCase / snake_case tag)와 일치해야 한다.

import type { SimulationStatus } from "./types";

export type VaultRole =
  | "owner_and_spender"
  | "owner_only"
  | "spender_only"
  | "watch_only";

export type VaultPolicyInput = {
  spender: string;
  destination: string;
  perTxLimitUsdc: string;
  periodLimitUsdc: string;
  periodDurationSecs: number;
  /** null 은 무기한(u64::MAX). 0 은 온체인 즉시 만료이므로 허용하지 않는다. */
  validUntil: number | null;
};

export type VaultPolicyView = {
  spender: string;
  destination: string;
  perTxLimitUsdc: string;
  periodLimitUsdc: string;
  perTxLimitUnits: string;
  periodLimitUnits: string;
  periodDurationSecs: number;
  validUntil: number | null;
  isUnlimitedExpiry: boolean;
};

export type VaultOnchainState = {
  address: string;
  factory: string;
  token: string;
  owner: string;
  pendingOwner: string | null;
  paused: boolean;
  balanceUsdc: string;
  balanceUnits: string;
  policy: VaultPolicyView;
  periodSpentUsdc: string;
  periodSpentUnits: string;
  periodEnd: number;
  remainingInPeriodUsdc: string;
  remainingInPeriodUnits: string;
  maxPullableUsdc: string;
  maxPullableUnits: string;
  role: VaultRole;
  isOwner: boolean;
  isSpender: boolean;
  isExternalOwner: boolean;
  ownerAccountIndex: number | null;
  blockNumber: string;
  blockTimestamp: number;
  connectedAt: number;
};

export type VaultPendingDeploy = {
  address: string;
  factory: string;
  txHash: string;
  connectedAt: number;
  failed: boolean;
};

export type VaultStatus = {
  connected: boolean;
  chainId: number;
  factoryAvailable: boolean;
  factoryAddress: string | null;
  vault: VaultOnchainState | null;
  pendingDeploy?: VaultPendingDeploy | null;
};

export type WithdrawAsset =
  | { kind: "usdc" }
  | { kind: "eth" }
  | { kind: "erc20"; tokenAddress: string };

export type VaultAction =
  | { kind: "create_vault"; owner: string; policy: VaultPolicyInput; salt: string }
  | { kind: "deposit"; vault: string; amountUsdc: string }
  | { kind: "pull"; vault: string; amountUsdc: string }
  | { kind: "set_policy"; vault: string; policy: VaultPolicyInput }
  | { kind: "pause"; vault: string }
  | { kind: "unpause"; vault: string }
  | { kind: "emergency_withdraw"; vault: string; asset: WithdrawAsset; to: string; amount: string };

export type VaultOwnerAction =
  | { kind: "pause" }
  | { kind: "unpause" }
  | { kind: "set_policy"; policy: VaultPolicyInput }
  | { kind: "emergency_withdraw"; asset: WithdrawAsset; to: string; amount: string };

export type VaultActionKind = VaultAction["kind"];

export type VaultPreview = {
  status: SimulationStatus;
  actionKind: VaultActionKind;
  chainId: number;
  targetContract: string;
  vaultAddress: string;
  recipient: string;
  onchainOwner: string;
  isExternalOwner: boolean;
  blockNumber: string;
  blockHash: string;
  blockTimestamp: number;
  checkedAt: number;
  gasEstimate?: string | null;
  estimatedFeeWei?: string | null;
  feeCeilingWei?: string | null;
  reviewId?: string | null;
  errorCode?: string | null;
  detail?: string | null;
};

export type VaultExecResult = {
  txHash: string;
  vaultAddress: string;
  actionKind: VaultActionKind;
  saved: boolean;
};

export type VaultCalldata = {
  chainId: number;
  to: string;
  value: string;
  data: string;
  rawCalldata: string;
  functionSignature: string;
  onchainOwner: string;
  summary: string;
};

export type VaultErrorCode =
  | "VAULT_UNAVAILABLE"
  | "FACTORY_MISMATCH"
  | "NOT_KURA_VAULT"
  | "VAULT_TOKEN_MISMATCH"
  | "VAULT_NOT_CONNECTED"
  | "NOT_OWNER"
  | "NOT_SPENDER"
  | "VAULT_PAUSED"
  | "ALREADY_PAUSED"
  | "NOT_PAUSED"
  | "SESSION_EXPIRED"
  | "EXCEEDS_PER_TX_LIMIT"
  | "EXCEEDS_PERIOD_LIMIT"
  | "ALREADY_DEPLOYED"
  | "ETH_BALANCE"
  | "USDC_BALANCE"
  | "VAULT_ETH_BALANCE"
  | "INVALID_DESTINATION"
  | "INVALID_LIMITS"
  | "INVALID_PERIOD_DURATION"
  | "INVALID_EXPIRY"
  | "INVALID_ADDRESS"
  | "INVALID_AMOUNT"
  | "ZERO_AMOUNT"
  | "INVALID_TOKEN"
  | "TOKEN_CODE"
  | "VAULT_PREDICTION"
  | "REVIEW_CHANGED"
  | "FEE_EXCEEDED"
  | "EXTERNAL_OWNER_CONFIRMATION_REQUIRED"
  | "STORAGE_CORRUPT"
  | "UNKNOWN";

export type VaultLoadState =
  | { kind: "idle" }
  | { kind: "loading" }
  | { kind: "unavailable"; chainId: number }
  | { kind: "disconnected"; chainId: number; factoryAddress: string }
  | { kind: "pending_deploy"; chainId: number; factoryAddress: string; pending: VaultPendingDeploy }
  | { kind: "connected"; chainId: number; factoryAddress: string; vault: VaultOnchainState }
  | { kind: "error"; chainId: number; code: VaultErrorCode; message: string; canDisconnect: boolean };

export type VaultSheetEntry = "overview" | "pull" | "deposit";
