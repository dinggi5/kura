// 금고 소유자 관리 폼 — 정책 수정 · 일시정지/재개 확인 · 긴급 회수(직접 서명 및 외부 소유자 콜데이터 공용).

import { useState } from "react";
import { cn } from "@/lib/cn";
import { fmtExact, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Account } from "@/lib/types";
import {
  isPositiveDecimalUnits,
  isValidEvmAddress,
  isValidPositiveRawUnits,
  validatePolicyDraft,
  type PolicyDraft,
} from "@/lib/vaultCore";
import type { VaultAction, VaultOnchainState, VaultOwnerAction, WithdrawAsset } from "@/lib/vaultTypes";
import { FieldHint, inputBase, primaryBtn, secondaryBtn } from "@/components/ui";
import { VaultDirectionBar } from "./VaultMoveForms";
import { VaultPolicyFields } from "./VaultPolicyFields";

export function VaultPolicyEditForm({
  vault,
  accounts,
  accountsVerified,
  asCalldata,
  initialDraft,
  onSubmitAction,
  onSubmitCalldata,
}: {
  vault: VaultOnchainState;
  accounts: Account[];
  accountsVerified: boolean;
  asCalldata: boolean;
  initialDraft?: PolicyDraft;
  onSubmitAction: (action: Extract<VaultAction, { kind: "set_policy" }>, draft: PolicyDraft) => void;
  onSubmitCalldata: (action: Extract<VaultOwnerAction, { kind: "set_policy" }>, draft: PolicyDraft) => void;
}) {
  const [draft, setDraft] = useState<PolicyDraft>(() =>
    initialDraft ?? {
      spender: vault.policy.spender,
      destination: vault.policy.destination,
      perTxLimitUsdc: vault.policy.perTxLimitUsdc,
      periodLimitUsdc: vault.policy.periodLimitUsdc,
      periodDurationSecs: vault.policy.periodDurationSecs,
      validUntil: vault.policy.isUnlimitedExpiry ? null : vault.policy.validUntil,
    },
  );
  const [touched, setTouched] = useState<Partial<Record<keyof PolicyDraft, boolean>>>({});

  const validation = validatePolicyDraft(draft, vault.address, Math.floor(Date.now() / 1000));
  const fieldErrors = validation.ok ? {} : validation.errors;

  function submit() {
    setTouched({
      spender: true,
      destination: true,
      perTxLimitUsdc: true,
      periodLimitUsdc: true,
      periodDurationSecs: true,
      validUntil: true,
    });
    if (!validation.ok) return;
    if (asCalldata) {
      onSubmitCalldata({ kind: "set_policy", policy: validation.policy }, draft);
    } else {
      onSubmitAction({ kind: "set_policy", vault: vault.address, policy: validation.policy }, draft);
    }
  }

  return (
    <div className="mt-4 space-y-4">
      <p className="text-sm leading-relaxed text-ink-500">
        {t(
          "진행 중인 기간의 누적 충전액은 정책을 바꿔도 그대로 유지됩니다.",
          "Amount already pulled in the current period stays intact after updating the policy.",
        )}
      </p>
      <VaultPolicyFields
        draft={draft}
        onChange={setDraft}
        errors={fieldErrors}
        touched={touched}
        onTouch={(f) => setTouched((prev) => ({ ...prev, [f]: true }))}
        accounts={accounts}
        accountsVerified={accountsVerified}
        defaultShowAdvanced
      />
      <button type="button" onClick={submit} className={primaryBtn}>
        {asCalldata ? t("콜데이터 만들기", "Build calldata") : t("미리보기 확인", "Review preview")}
      </button>
    </div>
  );
}

export function VaultPauseConfirm({
  vault,
  mode,
  asCalldata,
  onCancel,
  onConfirmAction,
  onConfirmCalldata,
}: {
  vault: VaultOnchainState;
  mode: "pause" | "unpause";
  asCalldata: boolean;
  onCancel: () => void;
  onConfirmAction: (action: Extract<VaultAction, { kind: "pause" | "unpause" }>) => void;
  onConfirmCalldata: (action: Extract<VaultOwnerAction, { kind: "pause" | "unpause" }>) => void;
}) {
  const isPause = mode === "pause";
  function proceed() {
    if (asCalldata) {
      onConfirmCalldata({ kind: mode });
    } else {
      onConfirmAction({ kind: mode, vault: vault.address });
    }
  }

  return (
    <div className="mt-4 space-y-4">
      <div className={cn("rounded-[var(--radius-control)] px-4 py-3.5 text-sm leading-relaxed", isPause ? "bg-danger-tint text-ink-900" : "bg-surface text-ink-700")}>
        {isPause
          ? t(
              "금고에서의 모든 충전을 온체인에서 즉시 멈춥니다. 급할 때는 왼쪽 긴급 잠금 버튼으로 비밀번호 없이 로컬 결제를 먼저 막을 수 있고, 정지 중에도 소유자 회수는 항상 실행됩니다.",
              "Stops all pulls on-chain. If you need an instant local stop without a password, use Emergency lock first; owner withdrawals always work while paused.",
            )
          : t(
              "일시정지를 풀고 설정된 한도 안에서 충전을 다시 허용합니다.",
              "Lifts the pause so pulls can resume within the active policy limits.",
            )}
      </div>

      <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-1.5 text-sm">
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("금고 주소", "Vault")}</dt>
          <dd className="font-mono text-ink-900">{shortenAddress(vault.address)}</dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("보관 잔액", "Vault balance")}</dt>
          <dd className="num font-medium text-ink-900">{fmtExact(vault.balanceUsdc)} USDC</dd>
        </div>
      </dl>

      <div className="grid grid-cols-2 gap-2.5">
        <button type="button" onClick={onCancel} className={cn(secondaryBtn, "h-11")}>
          {t("취소", "Cancel")}
        </button>
        <button
          type="button"
          onClick={proceed}
          className={cn(
            primaryBtn,
            isPause && "bg-danger text-danger-fg hover:not-disabled:bg-danger-hover",
          )}
        >
          {asCalldata
            ? t("콜데이터 만들기", "Build calldata")
            : isPause
              ? t("충전 정지", "Pause pulls")
              : t("충전 다시 열기", "Resume pulls")}
        </button>
      </div>
    </div>
  );
}

type AssetTab = "usdc" | "eth" | "erc20";

export type WithdrawDraft = {
  assetTab: AssetTab;
  tokenAddress: string;
  to: string;
  amount: string;
};

export function VaultWithdrawForm({
  vault,
  activeAddress: _activeAddress,
  asCalldata,
  initialDraft,
  onSubmitAction,
  onSubmitCalldata,
}: {
  vault: VaultOnchainState;
  activeAddress: string;
  asCalldata: boolean;
  initialDraft?: WithdrawDraft;
  onSubmitAction: (action: Extract<VaultAction, { kind: "emergency_withdraw" }>, draft: WithdrawDraft) => void;
  onSubmitCalldata: (action: Extract<VaultOwnerAction, { kind: "emergency_withdraw" }>, draft: WithdrawDraft) => void;
}) {
  const [assetTab, setAssetTab] = useState<AssetTab>(() => initialDraft?.assetTab ?? "usdc");
  const [tokenAddress, setTokenAddress] = useState(() => initialDraft?.tokenAddress ?? "");
  const [customTo, setCustomTo] = useState(() =>
    Boolean(initialDraft?.to && initialDraft.to.toLowerCase() !== vault.owner.toLowerCase()),
  );
  const [to, setTo] = useState(() => initialDraft?.to ?? vault.owner);
  const [amount, setAmount] = useState(() =>
    initialDraft?.amount ?? (isPositiveDecimalUnits(vault.balanceUsdc, 6) ? vault.balanceUsdc : ""),
  );
  const [touched, setTouched] = useState({ token: false, to: false, amount: false });

  const toTrim = (customTo ? to : vault.owner).trim();
  const toValid = isValidEvmAddress(toTrim);
  const toIsSelf = toTrim.toLowerCase() === vault.address.toLowerCase();
  const tokenTrim = tokenAddress.trim();
  const tokenValid =
    assetTab !== "erc20" ||
    (isValidEvmAddress(tokenTrim) && tokenTrim.toLowerCase() !== vault.token.toLowerCase());

  const amountValid =
    assetTab === "usdc"
      ? isPositiveDecimalUnits(amount, 6)
      : assetTab === "eth"
        ? isPositiveDecimalUnits(amount, 18)
        : isValidPositiveRawUnits(amount);

  function switchTab(next: AssetTab) {
    setAssetTab(next);
    setTouched({ token: false, to: false, amount: false });
    setAmount(next === "usdc" && isPositiveDecimalUnits(vault.balanceUsdc, 6) ? vault.balanceUsdc : "");
  }

  function submit() {
    setTouched({ token: true, to: true, amount: true });
    if (!toValid || toIsSelf || !tokenValid || !amountValid) return;
    const asset: WithdrawAsset =
      assetTab === "usdc"
        ? { kind: "usdc" }
        : assetTab === "eth"
          ? { kind: "eth" }
          : { kind: "erc20", tokenAddress: tokenTrim };
    const nextDraft: WithdrawDraft = { assetTab, tokenAddress, to, amount };
    if (asCalldata) {
      onSubmitCalldata({ kind: "emergency_withdraw", asset, to: toTrim, amount: amount.trim() }, nextDraft);
    } else {
      onSubmitAction(
        {
          kind: "emergency_withdraw",
          vault: vault.address,
          asset,
          to: toTrim,
          amount: amount.trim(),
        },
        nextDraft,
      );
    }
  }

  return (
    <div className="mt-4 space-y-4">
      <VaultDirectionBar
        from={t("온체인 금고", "On-chain vault")}
        to={customTo ? t("지정 주소", "Custom address") : t("소유자 지갑", "Owner wallet")}
      />
      <p className="text-sm leading-relaxed text-ink-500">
        {t(
          "한도와 일시정지 여부에 관계없이 지정한 주소로 금고 자산을 즉시 회수합니다.",
          "Withdraws vault assets immediately to the chosen address, even while paused.",
        )}
      </p>

      <div className="grid grid-cols-3 gap-1 rounded-[var(--radius-control)] bg-surface p-1">
        {(
          [
            ["usdc", "USDC"],
            ["eth", "ETH"],
            ["erc20", t("기타 토큰", "Other ERC-20")],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            onClick={() => switchTab(id)}
            className={cn(
              "h-8 rounded-lg text-sm font-medium transition-colors",
              assetTab === id ? "bg-bg text-ink-900" : "text-ink-500 hover:text-ink-900",
            )}
          >
            {label}
          </button>
        ))}
      </div>

      {assetTab === "erc20" && (
        <div>
          <label className="block text-sm font-medium text-ink-700">{t("토큰 컨트랙트 주소", "Token contract address")}</label>
          <input
            type="text"
            value={tokenAddress}
            onChange={(e) => setTokenAddress(e.target.value)}
            onBlur={() => setTouched((p) => ({ ...p, token: true }))}
            spellCheck={false}
            autoCapitalize="off"
            placeholder="0x…"
            className={cn(inputBase, "mt-1.5 font-mono text-sm", touched.token && !tokenValid && "border-danger")}
          />
          {touched.token && !tokenValid && (
            <FieldHint>
              {t("공식 USDC 외의 올바른 ERC-20 주소를 입력하십시오.", "Enter a valid non-USDC ERC-20 contract address.")}
            </FieldHint>
          )}
        </div>
      )}

      <div>
        <div className="flex items-center justify-between">
          <label className="text-sm font-medium text-ink-700">
            {assetTab === "erc20"
              ? t("회수 수량 (최소 단위 정수)", "Amount (raw base units)")
              : t(`회수 금액 (${assetTab.toUpperCase()})`, `Amount (${assetTab.toUpperCase()})`)}
          </label>
          {assetTab === "usdc" && isPositiveDecimalUnits(vault.balanceUsdc, 6) && (
            <button
              type="button"
              onClick={() => {
                setAmount(vault.balanceUsdc);
                setTouched((p) => ({ ...p, amount: true }));
              }}
              className="text-sm font-medium text-ok hover:text-ok-hover"
            >
              {t(`전액 (${fmtExact(vault.balanceUsdc)})`, `All (${fmtExact(vault.balanceUsdc)})`)}
            </button>
          )}
        </div>
        <input
          type="text"
          inputMode={assetTab === "erc20" ? "numeric" : "decimal"}
          value={amount}
          onChange={(e) => setAmount(e.target.value)}
          onBlur={() => setTouched((p) => ({ ...p, amount: true }))}
          placeholder={assetTab === "erc20" ? "1000000" : "0.00"}
          className={cn(inputBase, "mt-1.5 text-md num", touched.amount && !amountValid && "border-danger")}
        />
        {touched.amount && !amountValid && (
          <FieldHint>
            {assetTab === "erc20"
              ? t("0보다 큰 정수(최소 단위)를 입력하십시오.", "Enter a positive integer in base units.")
              : t("0보다 큰 금액을 입력하십시오.", "Enter an amount greater than 0.")}
          </FieldHint>
        )}
      </div>

      <div>
        <div className="flex items-center justify-between gap-2">
          <span className="text-sm font-medium text-ink-700">{t("받는 주소", "Recipient address")}</span>
          <button
            type="button"
            onClick={() => {
              setCustomTo((v) => {
                if (v) setTo(vault.owner);
                return !v;
              });
              setTouched((p) => ({ ...p, to: false }));
            }}
            className="text-sm text-ink-500 hover:text-ink-900"
          >
            {customTo ? t("소유자 주소로 고정", "Use owner address") : t("다른 주소로 변경", "Use another address")}
          </button>
        </div>
        {customTo ? (
          <>
            <input
              type="text"
              value={to}
              onChange={(e) => setTo(e.target.value)}
              onBlur={() => setTouched((p) => ({ ...p, to: true }))}
              spellCheck={false}
              autoCapitalize="off"
              placeholder="0x…"
              className={cn(
                inputBase,
                "mt-1.5 font-mono text-sm",
                touched.to && (!toValid || toIsSelf) && "border-danger",
              )}
            />
            {touched.to && !toValid && (
              <FieldHint>{t("올바른 Base(0x…) 주소를 입력하십시오.", "Enter a valid Base (0x…) address.")}</FieldHint>
            )}
            {touched.to && toValid && toIsSelf && (
              <FieldHint>{t("금고 자신으로는 회수할 수 없습니다.", "Cannot withdraw to the vault itself.")}</FieldHint>
            )}
          </>
        ) : (
          <div className="mt-1.5 flex items-baseline justify-between gap-3 rounded-[var(--radius-control)] bg-surface px-3.5 py-2.5 text-sm">
            <span className="text-ink-500 shrink-0">{t("금고 소유자", "Vault owner")}</span>
            <span dir="ltr" className="font-mono text-ink-900 truncate" title={vault.owner}>
              {shortenAddress(vault.owner)}
            </span>
          </div>
        )}
      </div>

      <button type="button" onClick={submit} className={primaryBtn}>
        {asCalldata ? t("회수 콜데이터 만들기", "Build withdrawal calldata") : t("회수 미리보기", "Review withdrawal")}
      </button>
    </div>
  );
}
