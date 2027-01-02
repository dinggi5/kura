// 온체인 금고 화면 표시용 한/영 문구·시간·오류 포맷터.

import { locale, t } from "./i18n";
import { decomposeDurationSecs, type PolicyFieldErrorCode } from "./vaultCore";
import type { VaultActionKind, VaultErrorCode } from "./vaultTypes";

export function vaultActionTitle(kind: VaultActionKind): string {
  switch (kind) {
    case "create_vault":
      return t("새 금고 만들기", "Create vault");
    case "deposit":
      return t("금고 입금", "Deposit to vault");
    case "pull":
      return t("금고에서 충전", "Pull from vault");
    case "set_policy":
      return t("충전 정책 수정", "Update pull policy");
    case "pause":
      return t("금고 충전 정지", "Pause vault pulls");
    case "unpause":
      return t("금고 충전 다시 열기", "Resume vault pulls");
    case "emergency_withdraw":
      return t("금고 회수", "Withdraw from vault");
  }
}

/** 실행 버튼에 쓰는 실제 동사 문구(«확인» 대신 행동 명시). */
export function vaultActionVerb(kind: VaultActionKind): string {
  switch (kind) {
    case "create_vault":
      return t("금고 만들기", "Create vault");
    case "deposit":
      return t("입금", "Deposit");
    case "pull":
      return t("충전", "Pull");
    case "set_policy":
      return t("정책 저장", "Save policy");
    case "pause":
      return t("충전 정지", "Pause pulls");
    case "unpause":
      return t("충전 다시 열기", "Resume pulls");
    case "emergency_withdraw":
      return t("회수", "Withdraw");
  }
}

export function formatVaultDuration(secs: number): string {
  const { value, unit } = decomposeDurationSecs(secs);
  if (unit === "day") return t(`${value}일`, value === 1 ? "1 day" : `${value} days`);
  if (unit === "hour") return t(`${value}시간`, value === 1 ? "1 hour" : `${value} hours`);
  if (unit === "min") return t(`${value}분`, value === 1 ? "1 min" : `${value} mins`);
  return t(`${value}초`, value === 1 ? "1 sec" : `${value} secs`);
}

export function formatVaultTimestamp(ts: number): string {
  const d = new Date(ts * 1000);
  const thisYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleString(locale(), {
    ...(thisYear ? {} : { year: "numeric" }),
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function policyFieldMessage(code: PolicyFieldErrorCode | undefined): string | null {
  switch (code) {
    case "invalid_address":
      return t("올바른 Base(0x…) 주소를 입력하십시오.", "Enter a valid Base (0x…) address.");
    case "self_destination":
      return t("금고 자신은 받는 주소로 쓸 수 없습니다.", "The vault address cannot be the destination.");
    case "invalid_limit":
      return t("0 이상의 USDC 금액(소수 6자리 이하)을 입력하십시오.", "Enter a USDC amount of 0 or more (up to 6 decimals).");
    case "exceeds_period":
      return t("1회 한도는 기간 한도 이하여야 합니다.", "Per-pull limit cannot exceed the period limit.");
    case "invalid_duration":
      return t("기간은 1초 이상 365일 이하여야 합니다.", "Period must be between 1 second and 365 days.");
    case "invalid_expiry":
      return t("현재 시각 이후의 만료 시각을 선택하십시오.", "Choose an expiry time in the future.");
    default:
      return null;
  }
}

/** 내부 오류 코드·스택 대신 사용자 행동 중심 문구로 변환한다. */
export function vaultErrorMessage(code: VaultErrorCode, detail?: string | null): string {
  switch (code) {
    case "VAULT_UNAVAILABLE":
      return t(
        "이 네트워크에서는 아직 온체인 금고를 쓸 수 없습니다.",
        "On-chain vaults aren't available on this network yet.",
      );
    case "FACTORY_MISMATCH":
      return t(
        "연결된 금고의 팩토리가 현재 네트워크와 맞지 않습니다. 연결을 해제한 뒤 다시 확인하십시오.",
        "The connected vault's factory doesn't match this network. Disconnect and check again.",
      );
    case "NOT_KURA_VAULT":
      return t(
        "공식 Kura 금고 주소가 아닙니다. 주소를 다시 확인하십시오.",
        "That address isn't an official Kura vault. Check the address.",
      );
    case "VAULT_TOKEN_MISMATCH":
      return t(
        "이 금고의 토큰이 현재 네트워크의 공식 USDC와 다릅니다.",
        "This vault's token doesn't match this network's official USDC.",
      );
    case "VAULT_NOT_CONNECTED":
      return t("연결된 금고가 없습니다.", "No vault is connected.");
    case "NOT_OWNER":
      return t("현재 계정은 이 금고의 소유자가 아닙니다.", "This account isn't the vault owner.");
    case "NOT_SPENDER":
      return t(
        "현재 계정은 이 금고에서 충전할 권한이 없습니다.",
        "This account isn't allowed to pull from this vault.",
      );
    case "VAULT_PAUSED":
      return t("금고가 일시정지되어 충전을 실행할 수 없습니다.", "The vault is paused, so pulls are blocked.");
    case "ALREADY_PAUSED":
      return t("금고가 이미 일시정지 상태입니다.", "The vault is already paused.");
    case "NOT_PAUSED":
      return t("금고가 일시정지 상태가 아닙니다.", "The vault isn't paused.");
    case "SESSION_EXPIRED":
      return t("충전 허용 기간이 끝났습니다. 소유자가 정책을 갱신해야 합니다.", "The pull permission has expired. The owner must update the policy.");
    case "EXCEEDS_PER_TX_LIMIT":
      return t("1회 충전 한도를 넘습니다.", "This amount exceeds the per-pull limit.");
    case "EXCEEDS_PERIOD_LIMIT":
      return t("남은 기간 충전 한도를 넘습니다.", "This amount exceeds the remaining period limit.");
    case "ALREADY_DEPLOYED":
      return t("같은 식별값으로 만든 금고가 이미 있습니다. 새 식별값을 생성하십시오.", "A vault with this salt already exists. Generate a new salt.");
    case "ETH_BALANCE":
      return t("네트워크 수수료를 낼 ETH 잔액이 부족합니다.", "Not enough ETH to cover the network fee.");
    case "USDC_BALANCE":
      return t("USDC 잔액이 부족합니다.", "Not enough USDC.");
    case "VAULT_ETH_BALANCE":
      return t("금고에 남아 있는 ETH 잔액이 부족합니다.", "The vault doesn't hold enough ETH.");
    case "USDC_TRANSFER":
      return t("USDC 전송이 거부되었습니다.", "The USDC transfer was rejected.");
    case "ETH_TRANSFER_FAILED":
      return t("받는 주소가 ETH를 받지 못했습니다.", "The recipient couldn't receive ETH.");
    case "INVALID_SALT":
      return t("금고 식별값을 확인하십시오.", "Check the vault salt.");
    case "GAS_LIMIT":
      return t("거래 가스를 추정하지 못했습니다.", "Couldn't estimate gas for this transaction.");
    case "ALREADY_INITIALIZED":
    case "REENTRANCY":
    case "EXECUTION_FAILED":
      return detail?.trim() || t("금고가 이 작업을 거부했습니다.", "The vault rejected this action.");
    case "SIGNING":
      return t("거래 서명을 완료하지 못했습니다.", "Couldn't sign the transaction.");
    case "ZERO_ADDRESS":
    case "INVALID_ADDRESS":
      return t("주소를 다시 확인하십시오.", "Check the address.");
    case "ABI_DECODE":
      return t("온체인 금고 응답을 해석하지 못했습니다.", "Couldn't decode the on-chain vault response.");
    case "CHAIN_ID":
      return t(
        "RPC와 선택한 네트워크가 다릅니다. 설정에서 RPC 주소를 확인하십시오.",
        "The RPC network differs from the selected network. Check your RPC setting.",
      );
    case "MULTICALL_CODE":
    case "MULTICALL_RESPONSE":
    case "MULTICALL_FAILED":
      return t(
        "RPC 응답을 검증하지 못했습니다. 네트워크와 RPC 설정을 확인하십시오.",
        "Couldn't verify the RPC response. Check the network and RPC settings.",
      );
    case "FEE_CEILING":
    case "REVIEW_CHANGED":
      return t(
        "금고 상태나 수수료가 바뀌었습니다. 새 미리보기를 확인하십시오.",
        "Vault state or fees changed. Review the updated preview.",
      );
    case "EXTERNAL_OWNER_CONFIRMATION_REQUIRED":
      return t(
        "외부 소유자 주소를 확인하고 동의 항목을 선택하십시오.",
        "Review the external owner address and confirm before depositing.",
      );
    case "ADDRESS_CONFIRMATION_REQUIRED":
      return t(
        "받는 주소 전체를 확인하고 동의 항목을 선택하십시오.",
        "Review the full recipient address and confirm before withdrawing.",
      );
    case "STORAGE_CORRUPT":
      return t(
        "금고 연결 정보가 손상되어 안전을 위해 불러오지 않았습니다.",
        "Vault connection data is damaged and was not loaded for safety.",
      );
    default:
      return (
        detail?.trim() ||
        t(
          "금고 상태를 확인하지 못했습니다. 잠시 후 다시 시도하십시오.",
          "Couldn't check the vault right now. Try again shortly.",
        )
      );
  }
}
