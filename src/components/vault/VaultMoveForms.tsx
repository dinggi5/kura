// 금고 연결 · 입금(핫월렛 → 금고) · 충전(금고 → 핫월렛) 입력 폼 묶음.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowRight, Check, Copy, Loader2 } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtExact, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { useCopy } from "@/lib/useCopy";
import {
  extractVaultErrorDetail,
  isPositiveDecimalUnits,
  isValidEvmAddress,
  isVaultPolicyExpired,
  parseNonNegDecimalUnits,
  parseVaultErrorCode,
} from "@/lib/vaultCore";
import { vaultErrorMessage } from "@/lib/vaultFormat";
import type { VaultAction, VaultOnchainState, VaultStatus } from "@/lib/vaultTypes";
import { FieldHint, inputBase, primaryBtn, secondaryBtn } from "@/components/ui";

export function VaultConnectForm({
  chainId,
  onConnected,
  onSealBlocked,
}: {
  chainId: number;
  onConnected: (status: VaultStatus) => void;
  onSealBlocked: () => void;
}) {
  const [address, setAddress] = useState("");
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busyRef = useRef(false);

  const valid = isValidEvmAddress(address);

  async function submit() {
    setTouched(true);
    if (!valid || busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const next = await invoke<VaultStatus>("connect_vault", {
        vaultAddress: address.trim(),
        chainId,
      });
      onConnected(next);
    } catch (e) {
      if (isSealBlocked(e)) {
        onSealBlocked();
        return;
      }
      const raw = String(e);
      setError(vaultErrorMessage(parseVaultErrorCode(raw), extractVaultErrorDetail(raw)));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return (
    <div className="mt-4 space-y-4">
      <p className="text-sm leading-relaxed text-ink-500">
        {t(
          "이미 배포한 Kura 금고 컨트랙트 주소를 연결합니다. 공식 팩토리와 USDC 토큰을 온체인에서 확인합니다.",
          "Connect an existing Kura vault contract. Its factory and official USDC token are verified on-chain.",
        )}
      </p>
      <div>
        <label className="block text-sm font-medium text-ink-700">{t("금고 주소", "Vault address")}</label>
        <input
          type="text"
          value={address}
          disabled={busy}
          onChange={(e) => {
            setAddress(e.target.value);
            if (error) setError(null);
          }}
          onBlur={() => setTouched(true)}
          onKeyDown={(e) => e.key === "Enter" && void submit()}
          spellCheck={false}
          autoCapitalize="off"
          placeholder="0x…"
          className={cn(inputBase, "mt-1.5 font-mono text-sm", touched && !valid && "border-danger")}
        />
        {touched && !valid && (
          <FieldHint>{t("올바른 Base(0x…) 금고 주소를 입력하십시오.", "Enter a valid Base (0x…) vault address.")}</FieldHint>
        )}
      </div>
      {error && <p role="alert" className="text-sm text-danger break-words">{error}</p>}
      <button type="button" onClick={() => void submit()} disabled={busy} className={primaryBtn}>
        {busy && <Loader2 size={15} className="animate-spin" />}
        {t("금고 연결", "Connect vault")}
      </button>
    </div>
  );
}

export function VaultDirectionBar({ from, to }: { from: string; to: string }) {
  return (
    <div className="flex items-center justify-center gap-2.5 rounded-[var(--radius-control)] bg-surface px-3.5 py-2.5 text-sm font-medium text-ink-900">
      <span>{from}</span>
      <ArrowRight size={14} aria-hidden className="shrink-0 text-ok" />
      <span>{to}</span>
    </div>
  );
}

export function VaultDepositForm({
  vault,
  walletUsdc,
  initialAmount,
  onSubmit,
}: {
  vault: VaultOnchainState;
  walletUsdc: string | undefined;
  initialAmount?: string;
  onSubmit: (action: Extract<VaultAction, { kind: "deposit" }>, amount: string) => void;
}) {
  const chain = useChain();
  const [source, setSource] = useState<"external" | "wallet">(() => (initialAmount ? "wallet" : "external"));
  const [copied, copy] = useCopy();
  const [amount, setAmount] = useState(initialAmount ?? "");
  const [touched, setTouched] = useState(false);

  const positive = isPositiveDecimalUnits(amount, 6);
  const amountUnits = parseNonNegDecimalUnits(amount, 6);
  const walletUnits = walletUsdc ? parseNonNegDecimalUnits(walletUsdc, 6) : null;
  const exceedsWallet = amountUnits !== null && walletUnits !== null && amountUnits > walletUnits;

  const fieldError = touched
    ? !positive
      ? t("0보다 큰 USDC 금액(소수 6자리 이하)을 입력하십시오.", "Enter a USDC amount greater than 0 (up to 6 decimals).")
      : exceedsWallet
        ? t("현재 핫월렛 USDC 잔액보다 큽니다.", "Exceeds your hot wallet USDC balance.")
        : null
    : null;

  function submit() {
    setTouched(true);
    if (!positive || exceedsWallet) return;
    onSubmit({ kind: "deposit", vault: vault.address, amountUsdc: amount.trim() }, amount.trim());
  }

  return (
    <div className="mt-4 space-y-4">
      <div className="grid grid-cols-2 gap-1 rounded-[var(--radius-control)] bg-surface p-1">
        <button
          type="button"
          onClick={() => setSource("external")}
          className={cn(
            "h-9 rounded-lg text-sm font-medium transition-colors",
            source === "external" ? "bg-bg text-ink-900" : "text-ink-500 hover:text-ink-900",
          )}
        >
          {t("외부에서 입금", "From outside")}
        </button>
        <button
          type="button"
          onClick={() => setSource("wallet")}
          className={cn(
            "h-9 rounded-lg text-sm font-medium transition-colors",
            source === "wallet" ? "bg-bg text-ink-900" : "text-ink-500 hover:text-ink-900",
          )}
        >
          {t("내 지갑에서", "From hot wallet")}
        </button>
      </div>

      {source === "external" ? (
        <div className="space-y-4">
          <VaultDirectionBar from={t("외부 지갑 · 거래소", "External / Exchange")} to={t("온체인 금고", "On-chain vault")} />
          <div className="flex justify-center pt-1">
            <div className="p-3.5 rounded-[var(--radius-control)] bg-qr-bg text-qr-fg border border-line">
              <QRCodeSVG value={vault.address} size={152} bgColor="transparent" fgColor="currentColor" level="M" />
            </div>
          </div>
          <p dir="ltr" className="font-mono text-sm text-ink-700 break-all text-center select-all">
            {vault.address}
          </p>
          <button
            type="button"
            onClick={() => void copy(vault.address)}
            className={cn(secondaryBtn, "w-full h-11 bg-bg border border-line hover:not-disabled:bg-surface-hover")}
          >
            {copied ? <Check size={14} className="text-ok" /> : <Copy size={14} />}
            {copied ? t("금고 주소 복사됨", "Vault address copied") : t("금고 주소 복사", "Copy vault address")}
          </button>
          <p className="text-sm leading-relaxed text-ink-500">
            {t(
              `반드시 ${chain.depositNetwork ?? chain.name} 네트워크로 USDC만 보내십시오. 외부에서 보낸 USDC는 금고에 바로 쌓입니다.`,
              `Send only USDC on ${chain.depositNetwork ?? chain.name}. External transfers land directly in your vault.`,
            )}
          </p>
        </div>
      ) : (
        <div className="space-y-4">
          <VaultDirectionBar from={t("내 지갑", "Hot wallet")} to={t("온체인 금고", "On-chain vault")} />
          <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-1.5 text-sm">
            <div className="flex items-baseline justify-between gap-3">
              <dt className="text-ink-500">{t("내 핫월렛 USDC", "Hot wallet USDC")}</dt>
              <dd className="num font-medium text-ink-900">{fmtExact(walletUsdc)} USDC</dd>
            </div>
            <div className="flex items-baseline justify-between gap-3">
              <dt className="text-ink-500">{t("받는 금고", "Target vault")}</dt>
              <dd className="font-mono text-ink-700">{shortenAddress(vault.address)}</dd>
            </div>
          </dl>

          {vault.isExternalOwner && (
            <p className="rounded-[var(--radius-control)] bg-danger-tint px-3.5 py-2.5 text-sm leading-relaxed text-danger">
              {t(
                "이 금고의 소유자는 외부 지갑입니다. 다음 단계에서 소유자 주소를 확인한 뒤 입금합니다.",
                "This vault is owned by an external wallet. You will confirm the owner address in the next step.",
              )}
            </p>
          )}

          <div>
            <div className="flex items-center justify-between">
              <label className="text-sm font-medium text-ink-700">{t("입금 금액 (USDC)", "Deposit amount (USDC)")}</label>
              {walletUsdc && isPositiveDecimalUnits(walletUsdc, 6) && (
                <button
                  type="button"
                  onClick={() => {
                    setAmount(walletUsdc);
                    setTouched(true);
                  }}
                  className="text-sm font-medium text-ok hover:text-ok-hover"
                >
                  {t("최대", "Max")}
                </button>
              )}
            </div>
            <input
              type="text"
              inputMode="decimal"
              value={amount}
              onChange={(e) => setAmount(e.target.value)}
              onBlur={() => setTouched(true)}
              onKeyDown={(e) => e.key === "Enter" && submit()}
              placeholder="0.00"
              className={cn(inputBase, "mt-1.5 text-md num", fieldError && "border-danger")}
            />
            {fieldError && <FieldHint>{fieldError}</FieldHint>}
          </div>

          <button type="button" onClick={submit} className={primaryBtn}>
            {t("미리보기 확인", "Review preview")}
          </button>
        </div>
      )}
    </div>
  );
}

export function VaultPullForm({
  vault,
  initialAmount,
  onSubmit,
}: {
  vault: VaultOnchainState;
  initialAmount?: string;
  onSubmit: (action: Extract<VaultAction, { kind: "pull" }>, amount: string) => void;
}) {
  const [amount, setAmount] = useState(initialAmount ?? "");
  const [touched, setTouched] = useState(false);

  const positive = isPositiveDecimalUnits(amount, 6);
  const amountUnits = parseNonNegDecimalUnits(amount, 6);
  const perTxUnits = parseNonNegDecimalUnits(vault.policy.perTxLimitUsdc, 6);
  const remUnits = parseNonNegDecimalUnits(vault.remainingInPeriodUsdc, 6);
  const expired = isVaultPolicyExpired(vault.policy, vault.blockTimestamp);

  const limitHint =
    positive && amountUnits !== null
      ? perTxUnits !== null && amountUnits > perTxUnits
        ? t("1회 한도를 넘습니다. 미리보기에서 온체인 차단을 확인할 수 있습니다.", "Exceeds the per-pull limit. Preview will verify the on-chain block.")
        : remUnits !== null && amountUnits > remUnits
          ? t("남은 기간 한도를 넘습니다. 미리보기에서 온체인 차단을 확인할 수 있습니다.", "Exceeds the remaining period limit. Preview will verify the on-chain block.")
          : null
      : null;

  function submit() {
    setTouched(true);
    if (!positive) return;
    onSubmit({ kind: "pull", vault: vault.address, amountUsdc: amount.trim() }, amount.trim());
  }

  return (
    <div className="mt-4 space-y-4">
      <VaultDirectionBar from={t("온체인 금고", "On-chain vault")} to={t("내 지갑", "Hot wallet")} />
      <dl className="rounded-[var(--radius-control)] bg-surface px-4 py-3 space-y-1.5 text-sm">
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("지금 충전 가능", "Available to pull")}</dt>
          <dd className="num font-semibold text-ink-900">{fmtExact(vault.maxPullableUsdc)} USDC</dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("1회 한도", "Per-pull limit")}</dt>
          <dd className="num text-ink-700">{fmtExact(vault.policy.perTxLimitUsdc)} USDC</dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("기간 남은 한도", "Remaining in period")}</dt>
          <dd className="num text-ink-700">
            {fmtExact(vault.remainingInPeriodUsdc)} / {fmtExact(vault.policy.periodLimitUsdc)} USDC
          </dd>
        </div>
        <div className="flex items-baseline justify-between gap-3">
          <dt className="text-ink-500">{t("받는 주소", "Destination")}</dt>
          <dd className="font-mono text-ink-700">{shortenAddress(vault.policy.destination)}</dd>
        </div>
      </dl>

      {vault.paused && (
        <p className="rounded-[var(--radius-control)] bg-danger-tint px-3.5 py-2.5 text-sm text-danger">
          {t("금고가 일시정지 상태라 충전이 온체인에서 차단됩니다.", "The vault is paused, so pulls are blocked on-chain.")}
        </p>
      )}
      {!vault.paused && expired && (
        <p className="rounded-[var(--radius-control)] bg-danger-tint px-3.5 py-2.5 text-sm text-danger">
          {t("충전 허용 기간이 만료되었습니다.", "The pull permission has expired.")}
        </p>
      )}

      <div>
        <div className="flex items-center justify-between">
          <label className="text-sm font-medium text-ink-700">{t("충전 금액 (USDC)", "Pull amount (USDC)")}</label>
          {isPositiveDecimalUnits(vault.maxPullableUsdc, 6) && (
            <button
              type="button"
              onClick={() => {
                setAmount(vault.maxPullableUsdc);
                setTouched(true);
              }}
              className="text-sm font-medium text-ok hover:text-ok-hover"
            >
              {t("최대", "Max")}
            </button>
          )}
        </div>
        <input
          type="text"
          inputMode="decimal"
          value={amount}
          onChange={(e) => setAmount(e.target.value)}
          onBlur={() => setTouched(true)}
          onKeyDown={(e) => e.key === "Enter" && submit()}
          placeholder="0.00"
          className={cn(inputBase, "mt-1.5 text-md num", touched && !positive && "border-danger")}
        />
        {touched && !positive && (
          <FieldHint>{t("0보다 큰 USDC 금액(소수 6자리 이하)을 입력하십시오.", "Enter a USDC amount greater than 0 (up to 6 decimals).")}</FieldHint>
        )}
        {limitHint && <p className="mt-1.5 text-sm text-ink-500">{limitHint}</p>}
      </div>

      <button type="button" onClick={submit} className={primaryBtn}>
        {t("미리보기 확인", "Review preview")}
      </button>
    </div>
  );
}
