// 온체인 금고 공통 미리보기·외부 소유자 확인·비밀번호 서명 실행·완료/불명 결과 뷰.
// 30초 TTL 만료 시 제출을 차단하고 재확인을 요구하며, 전송/불명 단계에서는 이탈과 언어 리로드를 막는다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import { AlertTriangle, Check, ExternalLink, Loader2, Lock, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtExact, formatBaseUnits, shortenAddress } from "@/lib/format";
import { holdLangReload, t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { useSimilarAddress } from "@/lib/useSimilarAddress";
import { useVaultPreview } from "@/lib/useVault";
import { asVaultExecFail, extractVaultErrorDetail, parseVaultErrorCode } from "@/lib/vaultCore";
import { vaultActionTitle, vaultActionVerb, vaultErrorMessage } from "@/lib/vaultFormat";
import type { VaultAction, VaultExecResult } from "@/lib/vaultTypes";
import { SimilarAddressAlert } from "@/components/SimilarAddressAlert";
import { primaryBtn, PwInput, secondaryBtn } from "@/components/ui";
import { Skel } from "@/components/win";

type ExecStep = "confirm" | "submitting" | "done" | "unknown";

function actionAmountSummary(action: VaultAction): string | null {
  if (action.kind === "deposit" || action.kind === "pull") {
    return `${fmtExact(action.amountUsdc)} USDC`;
  }
  if (action.kind === "emergency_withdraw") {
    if (action.asset.kind === "usdc") return `${fmtExact(action.amount)} USDC`;
    if (action.asset.kind === "eth") return `${fmtExact(action.amount)} ETH`;
    return `${action.amount} (${shortenAddress(action.asset.tokenAddress)})`;
  }
  return null;
}

/** 앞뒤만 같은 주소를 가려내도록 서명 전에는 줄이지 않고 전체를 보여 준다. */
function AddressRow({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt className="text-ink-500">{label}</dt>
      <dd dir="ltr" className="font-mono text-ink-900 break-all select-text">{value}</dd>
    </div>
  );
}

export function VaultActionConfirm({
  action,
  chainId,
  account,
  locked,
  onSealBlocked,
  onBusy,
  onDone,
}: {
  action: VaultAction;
  chainId: number;
  account: number;
  locked: boolean;
  onSealBlocked: () => void;
  onBusy: (busy: boolean) => void;
  onDone: (result?: VaultExecResult) => void;
}) {
  const chain = useChain();
  // 진입 시점의 체인·계정을 고정해 다른 창 전환 시에도 전송·완료·불명 화면이 흔들리지 않게 보호한다.
  const seen = useRef({ chain, chainId, account });
  const [step, setStep] = useState<ExecStep>("confirm");
  const [confirmSeq, setConfirmSeq] = useState(0);
  const [password, setPassword] = useState("");
  const [externalConfirmed, setExternalConfirmed] = useState(false);
  const [execError, setExecError] = useState<string | null>(null);
  const [txHash, setTxHash] = useState<string | null>(null);
  const [execResult, setExecResult] = useState<VaultExecResult | null>(null);
  const busyRef = useRef(false);
  const onBusyRef = useRef(onBusy);
  onBusyRef.current = onBusy;

  const busy = step === "submitting" || step === "done" || step === "unknown";
  useEffect(() => {
    onBusyRef.current(busy);
  }, [busy]);
  useEffect(() => () => onBusyRef.current(false), []);
  useEffect(() => holdLangReload(), []);

  const previewQuery = useVaultPreview(
    step === "confirm" ? { action, chainId: seen.current.chainId, account: seen.current.account } : null,
    JSON.stringify([confirmSeq]),
  );
  const { preview, expired, loading, error: previewError, refresh } = previewQuery;

  // 미리보기 오류 중 설정 봉인 차단을 상위 배너와 동기화한다.
  useEffect(() => {
    if (previewError && isSealBlocked(previewError)) onSealBlocked();
  }, [previewError, onSealBlocked]);

  // 미리보기가 갱신되거나 만료되면 외부 소유자 확인과 비밀번호를 다시 받는다.
  useEffect(() => {
    setPassword("");
    setExternalConfirmed(false);
  }, [preview?.reviewId, expired, confirmSeq]);

  const needsExternalConfirm =
    action.kind === "deposit" && preview?.status === "ok" && preview.isExternalOwner;
  const withdrawTo =
    action.kind === "emergency_withdraw" &&
    preview?.status === "ok" &&
    !expired &&
    action.to.trim().toLowerCase() !== preview.onchainOwner.toLowerCase()
      ? action.to.trim()
      : "";
  const similar = useSimilarAddress(
    withdrawTo,
    seen.current.chainId,
    seen.current.account,
    JSON.stringify([action.kind === "emergency_withdraw" ? action.asset : null, preview?.reviewId ?? "", confirmSeq]),
  );
  useEffect(() => {
    if (similar.error && isSealBlocked(similar.error)) onSealBlocked();
  }, [similar.error, onSealBlocked]);
  const similarReady =
    !withdrawTo ||
    (Boolean(similar.similarCheck) && !similar.loading && !similar.failed &&
      (!similar.needsAddrConfirm || similar.addrConfirmed));
  const previewReady = previewQuery.canSubmit() && !locked;
  const canSubmit =
    step === "confirm" &&
    previewReady &&
    Boolean(password) &&
    !busyRef.current &&
    (!needsExternalConfirm || externalConfirmed) &&
    similarReady;

  async function execute() {
    if (!canSubmit || !preview?.reviewId || !preview.feeCeilingWei) return;
    busyRef.current = true;
    onBusy(true);
    const pw = password;
    setPassword("");
    setExecError(null);
    setStep("submitting");
    try {
      const res = await invoke<VaultExecResult>("execute_vault_action", {
        password: pw,
        action,
        chainId: seen.current.chainId,
        account: seen.current.account,
        reviewId: preview.reviewId,
        maxFeeWei: preview.feeCeilingWei,
        externalOwnerConfirmed: needsExternalConfirm ? externalConfirmed : null,
        addressConfirmed: withdrawTo ? similar.addrConfirmed : null,
      });
      setTxHash(res.txHash);
      setExecResult(res);
      setStep("done");
    } catch (e) {
      const f = asVaultExecFail(e);
      if (f.unknownHash) {
        setTxHash(f.unknownHash);
        setStep("unknown");
        return;
      }
      busyRef.current = false;
      onBusy(false);
      if (isSealBlocked(f.msg)) {
        onSealBlocked();
        return;
      }
      const code = parseVaultErrorCode(f.msg);
      const detail = extractVaultErrorDetail(f.msg);
      setExecError(code === "UNKNOWN" ? (detail ?? f.msg) : vaultErrorMessage(code, detail));
      setExternalConfirmed(false);
      setConfirmSeq((n) => n + 1);
      setStep("confirm");
    }
  }

  const amountText = actionAmountSummary(action);
  const dangerAction = action.kind === "pause";

  if (step === "submitting") {
    return (
      <div className="mt-8 flex flex-col items-center py-8">
        <Loader2 size={28} className="animate-spin text-ok" />
        <p className="mt-4 text-md text-ink-500">
          {t("서명하고 전송하는 중…", "Signing and sending…")}
        </p>
      </div>
    );
  }

  if (step === "done" && txHash) {
    return (
      <div className="mt-6 flex flex-col items-center py-3">
        <motion.div
          initial={{ scale: 0.7, opacity: 0 }}
          animate={{ scale: 1, opacity: 1 }}
          transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
          className="w-14 h-14 rounded-full flex items-center justify-center bg-ok text-ok-fg"
        >
          <Check size={26} strokeWidth={2.75} />
        </motion.div>
        <p className="mt-4 text-lg font-semibold tracking-tight text-ink-900">
          {action.kind === "create_vault"
            ? t("금고 배포 거래를 보냈습니다", "Vault deployment sent")
            : t("전송 완료", "Sent")}
        </p>
        {amountText && <p className="mt-1 text-md text-ink-500 num">{amountText}</p>}
        {action.kind === "create_vault" && execResult?.vaultAddress && (
          <p dir="ltr" className="mt-2 font-mono text-sm text-ink-500 break-all text-center select-text">
            {execResult.vaultAddress}
          </p>
        )}
        <button
          type="button"
          onClick={() => openUrl(seen.current.chain.explorerTx + txHash).catch(() => {})}
          className={cn(secondaryBtn, "mt-5 w-full bg-bg border border-line hover:not-disabled:bg-surface-hover")}
        >
          <ExternalLink size={14} />
          {t(`${seen.current.chain.explorerName}에서 보기`, `View on ${seen.current.chain.explorerName}`)}
        </button>
        <button type="button" onClick={() => onDone(execResult ?? undefined)} className={cn(primaryBtn, "mt-2.5")}>
          {t("완료", "Done")}
        </button>
      </div>
    );
  }

  if (step === "unknown" && txHash) {
    return (
      <div className="mt-6 flex flex-col items-center py-3">
        <AlertTriangle size={30} strokeWidth={1.75} className="text-danger" />
        <p className="mt-4 text-lg font-semibold tracking-tight text-ink-900">
          {t("보냈는지 아직 모릅니다", "Not sure it went out yet")}
        </p>
        {amountText && <p className="mt-1 text-md text-ink-500 num">{amountText}</p>}
        <p className="mt-3 text-center text-sm leading-relaxed text-ink-500">
          {t(
            "체인에 들어갔을 수 있습니다. 다시 보내기 전에 내역이나 익스플로러에서 먼저 확인하십시오.",
            "It may have gone through. Check History or the explorer before sending again.",
          )}
        </p>
        <p dir="ltr" className="mt-2 font-mono text-sm text-ink-500 break-all text-center select-text">
          {txHash}
        </p>
        <button
          type="button"
          onClick={() => openUrl(seen.current.chain.explorerTx + txHash).catch(() => {})}
          className={cn(secondaryBtn, "mt-5 w-full bg-bg border border-line hover:not-disabled:bg-surface-hover")}
        >
          <ExternalLink size={14} />
          {t(`${seen.current.chain.explorerName}에서 보기`, `View on ${seen.current.chain.explorerName}`)}
        </button>
        <button type="button" onClick={() => onDone()} className={cn(primaryBtn, "mt-2.5")}>
          {t("닫기", "Close")}
        </button>
      </div>
    );
  }

  const previewCode = preview?.errorCode
    ? parseVaultErrorCode(preview.errorCode)
    : previewError
      ? parseVaultErrorCode(previewError)
      : "UNKNOWN";
  const previewBlockMsg = previewError
    ? vaultErrorMessage(previewCode, extractVaultErrorDetail(previewError))
    : expired
      ? t("미리보기가 만료되었습니다. 다시 확인하십시오.", "Preview expired. Check again.")
      : preview && preview.status !== "ok"
        ? vaultErrorMessage(previewCode, preview.detail)
        : null;

  return (
    <div className="mt-4 space-y-4">
      <div className="text-center">
        <p className="text-sm text-ink-500">{vaultActionTitle(action.kind)}</p>
        {amountText && <p className="mt-1 text-lg font-semibold text-ink-900 num">{amountText}</p>}
      </div>

      {execError && <p role="alert" className="text-sm text-danger break-words">{execError}</p>}

      <section
        aria-live="polite"
        className="min-h-[132px] flex flex-col justify-center rounded-[var(--radius-control)] bg-surface px-4 py-3.5 text-sm"
      >
        {loading ? (
          <div className="space-y-2.5" role="status" aria-label={t("온체인 시뮬레이션 확인 중", "Checking on-chain simulation")}>
            <p className="flex items-center gap-2 text-ink-500">
              <Loader2 size={13} className="animate-spin" />
              {t("온체인 시뮬레이션과 수수료를 확인하고 있습니다.", "Checking on-chain simulation and fee…")}
            </p>
            <div className="space-y-2">
              <div className="flex justify-between gap-4"><Skel className="h-3.5 w-20" /><Skel className="h-3.5 w-28" /></div>
              <div className="flex justify-between gap-4"><Skel className="h-3.5 w-16" /><Skel className="h-3.5 w-24" /></div>
              <div className="flex justify-between gap-4"><Skel className="h-3.5 w-24" /><Skel className="h-3.5 w-20" /></div>
            </div>
          </div>
        ) : !previewBlockMsg && preview?.status === "ok" ? (
          <dl className="space-y-1.5">
            <AddressRow label={t("금고 주소", "Vault")} value={preview.vaultAddress} />
            {action.kind === "emergency_withdraw" && action.asset.kind === "erc20" && (
              <AddressRow label={t("토큰 계약", "Token contract")} value={action.asset.tokenAddress} />
            )}
            {(action.kind === "create_vault" || action.kind === "set_policy") && (
              <>
                <AddressRow label={t("충전 권한자", "Spender")} value={action.policy.spender} />
                <AddressRow label={t("충전 받는 주소", "Destination")} value={action.policy.destination} />
              </>
            )}
            {preview.recipient && preview.recipient.toLowerCase() !== preview.vaultAddress.toLowerCase() && (
              <AddressRow label={t("받는 주소", "Recipient")} value={preview.recipient} />
            )}
            <AddressRow label={t("소유자", "Owner")} value={preview.onchainOwner} />
            <div className="flex items-baseline justify-between gap-3">
              <dt className="text-ink-500">{t("예상 수수료", "Estimated fee")}</dt>
              <dd className="num text-ink-900">{formatBaseUnits(preview.estimatedFeeWei ?? "", 18)} ETH</dd>
            </div>
            {preview.feeCeilingWei && preview.feeCeilingWei !== preview.estimatedFeeWei && (
              <div className="flex items-baseline justify-between gap-3">
                <dt className="text-ink-500">{t("최대 수수료", "Maximum fee")}</dt>
                <dd className="num text-ink-700">{formatBaseUnits(preview.feeCeilingWei, 18)} ETH</dd>
              </div>
            )}
          </dl>
        ) : (
          <div className="space-y-2">
            <p role="alert" className="text-danger break-words">{previewBlockMsg}</p>
            <button
              type="button"
              onClick={() => {
                setExecError(null);
                refresh();
              }}
              className="inline-flex items-center gap-1.5 font-medium text-ink-900"
            >
              <RefreshCw size={13} />
              {t("다시 확인", "Check again")}
            </button>
          </div>
        )}
      </section>

      {needsExternalConfirm && preview && (
        <label className="flex items-start gap-2.5 rounded-[var(--radius-control)] bg-danger-tint p-3.5 text-sm cursor-pointer">
          <input type="checkbox" checked={externalConfirmed} onChange={(e) => setExternalConfirmed(e.target.checked)} className="mt-0.5 shrink-0" />
          <span className="min-w-0 space-y-1 text-ink-900 leading-relaxed">
            <span className="block font-medium text-danger">{t("외부 소유자 금고 입금 확인", "Confirm external-owner vault deposit")}</span>
            <span dir="ltr" className="block font-mono text-sm break-all select-text text-ink-700">{preview.onchainOwner}</span>
            <span className="block text-ink-700">{t("이 외부 소유자 주소가 본인의 콜드 지갑임을 확인했습니다. 회수와 정책 변경은 이 소유자 지갑에서만 가능합니다.", "I verified this external owner address belongs to my cold wallet. Only that owner can change policy or withdraw.")}</span>
          </span>
        </label>
      )}

      {withdrawTo && similar.loading && (
        <p className="text-sm text-ink-500">{t("받는 주소 확인 중…", "Checking recipient address…")}</p>
      )}
      {withdrawTo && similar.failed && (
        <p role="alert" className="text-sm text-danger">
          {t("받는 주소를 확인하지 못했습니다.", "Couldn't check the recipient address.")}{" "}
          <button type="button" className="underline" onClick={similar.refresh}>{t("다시 확인", "Check again")}</button>
        </p>
      )}
      {withdrawTo && similar.similarCheck && !similar.failed && (
        <SimilarAddressAlert address={withdrawTo} matches={similar.similarCheck.matches} unreadable={similar.similarCheck.unreadable} confirmed={similar.addrConfirmed} onConfirm={similar.setAddrConfirmed} />
      )}

      <fieldset disabled={!previewReady || (needsExternalConfirm && !externalConfirmed) || !similarReady}>
        <PwInput value={password} onChange={setPassword} placeholder={t("지갑 비밀번호", "Wallet password")} onEnter={() => void execute()} />
      </fieldset>

      <button type="button" disabled={!canSubmit} onClick={() => void execute()} className={cn(primaryBtn, dangerAction && "bg-danger text-danger-fg hover:not-disabled:bg-danger-hover")}>
        <Lock size={15} />
        {vaultActionVerb(action.kind)}
      </button>
    </div>
  );
}
