import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Bot, FileSignature, Loader2, Lock } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtCountdown, fmtExact, parseBaseUnits, secsLeft } from "@/lib/format";
import type { Account, Balances, PaymentRequest } from "@/lib/types";
import { isSealBlocked } from "@/lib/seal";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus, PwInput } from "./ui";
import { ApprovalFacts } from "./approval/ApprovalFacts";
import { RiskWarnings } from "./approval/RiskWarnings";
import { useApprovalData } from "./approval/useApprovalData";
import { SimilarAddressAlert } from "./SimilarAddressAlert";
import { SimulationPreview } from "./SimulationPreview";

export function PaymentApprovalModal({
  request, locked, balances, accounts, onResolved, onSealBlocked, simulationBlocked, reviewChanged,
}: {
  request: PaymentRequest;
  locked: boolean;
  balances: Balances | null;
  accounts: Account[];
  onResolved: () => void;
  onSealBlocked: () => void;
  simulationBlocked: boolean;
  reviewChanged: boolean;
}) {
  const chain = useChain();
  const dialogRef = useDialogFocus();
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [remaining, setRemaining] = useState(() => secsLeft(request.created));
  useEffect(() => {
    const h = setInterval(() => setRemaining(secsLeft(request.created)), 1000);
    return () => clearInterval(h);
  }, [request.created]);

  const isX402 = request.kind === "x402";
  const chainMismatch = !!request.chain_id && request.chain_id !== chain.id;
  const tokenOk = isX402 ? request.token === "USDC" :
    (!request.kind || request.kind === "transfer") && ["USDC", "ETH"].includes(request.token);
  const decimals = request.token === "ETH" ? 18 : 6;
  const need = parseBaseUnits(request.amount, decimals);
  const have = parseBaseUnits(request.token === "ETH" ? balances?.eth : balances?.usdc, decimals);
  const insufficient = !chainMismatch && need != null && have != null && need > have;
  const valid = tokenOk && !chainMismatch && remaining > 0;
  const data = useApprovalData(request, valid);
  const { password, setPassword, report, riskReady, needsAddrConfirm, addrConfirmed, preview } = data;

  function canApprove() {
    return Boolean(password) && !busy && !busyRef.current && !locked && valid && !insufficient &&
      secsLeft(request.created) > 0 && riskReady && preview.canSubmit() &&
      (!needsAddrConfirm || addrConfirmed);
  }

  async function resolve(approve: boolean) {
    if (busyRef.current || (approve && (!canApprove() || !report))) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setPassword("");
    try {
      if (approve) {
        await invoke("approve_payment", {
          id: request.id, password, reviewId: report!.review_id, addressConfirmed: addrConfirmed,
          maxFeeWei: isX402 ? undefined : preview.simulation?.feeCeilingWei ?? undefined,
        });
      } else {
        await invoke("reject_payment", {
          id: request.id, reason: t("사용자가 거부함", "Rejected by the user"),
        });
      }
      onResolved();
    } catch (e) {
      if (String(e).includes("REVIEW_CHANGED") || String(e).includes("FEE_EXCEEDED")) data.refreshReview();
      else if (String(e).includes("SIMULATION_BLOCKED")) {
        data.refreshReview(false);
        setError(t("최종 거래 검사를 통과하지 못했어요. 새 미리보기를 확인하세요.",
          "The final transaction check failed. Review the new preview."));
      } else if (isSealBlocked(e)) onSealBlocked();
      else setError(String(e));
      busyRef.current = false;
      setBusy(false);
    }
  }

  const amount = fmtExact(request.amount);
  return (
    <motion.div initial={{ opacity: 0 }} animate={{ opacity: 1 }} className={modalOverlay}>
      <motion.section ref={dialogRef} tabIndex={-1} role="dialog" aria-modal="true"
        aria-label={t("AI 결제 요청 승인", "Approve AI payment request")}
        className={cn(modalCard, "space-y-4 p-6 outline-none")}>
        <header className="flex items-center justify-between text-sm">
          <span className="flex items-center gap-1.5 font-medium text-ok">
            <Bot size={14} />
            {isX402 ? t("AI x402 결제 요청", "AI x402 payment request") : t("AI 결제 요청", "AI payment request")}
          </span>
          <span className="num text-ink-500">{fmtCountdown(remaining)}</span>
        </header>
        <div className="flex flex-wrap items-baseline justify-center gap-2 py-2 break-all">
          <span className={cn("balance num text-ink-900", amount.length > 7 ? "text-lg" : "text-hero")}>{amount}</span>
          <span className="text-md font-medium text-ink-700">{request.token}</span>
        </div>
        <ApprovalFacts request={request} accounts={accounts} chainMismatch={chainMismatch}
          showTrust={riskReady && !data.unreadable && !data.risks.some((r) => r.kind === "pay_to_changed")} />
        {locked && <p className="text-sm text-danger">{t("긴급 잠금을 먼저 해제하세요.", "Turn off emergency lock first.")}</p>}
        {!tokenOk && <p className="text-sm text-danger">{t("지원하지 않는 결제 방식 또는 토큰이에요.", "Unsupported payment type or token.")}</p>}
        {insufficient && <p className="text-sm text-danger">{t(`${request.token} 잔액이 부족해요.`, `Insufficient ${request.token} balance.`)}</p>}
        {(data.changed || reviewChanged) && <p role="alert" className="text-sm text-danger">
          {t("결제 정보나 수수료가 바뀌었어요. 새 미리보기를 확인하세요.", "Payment details or fees changed. Review the new preview.")}
        </p>}
        {simulationBlocked && <p role="alert" className="text-sm text-danger">
          {t("자율 결제 검사를 통과하지 못했어요. 미리보기를 확인하세요.", "The autopay check failed. Review the preview.")}
        </p>}
        {valid && !riskReady && (data.riskFailed ? (
          <div role="alert" className="space-y-2 text-sm text-danger">
            <p>{t("결제 위험을 확인하지 못했어요.", "Couldn't check payment risks.")}</p>
            <button type="button" onClick={() => data.refreshReview(false)} className="underline">{t("다시 확인", "Check again")}</button>
          </div>
        ) : <p className="text-sm text-ink-500">{t("결제 정보를 확인하고 있어요.", "Checking payment details…")}</p>)}
        {riskReady && <>
          <RiskWarnings risks={data.risks} request={request} />
          <SimilarAddressAlert address={request.to.trim()} matches={data.matches} unreadable={data.unreadable}
            confirmed={addrConfirmed} onConfirm={data.setAddrConfirmed} disabled={busy} />
          <SimulationPreview {...preview} x402={isX402} disabled={busy} />
        </>}
        <fieldset disabled={busy || locked || !valid || !riskReady || !preview.canSubmit()}>
          <PwInput value={password} onChange={setPassword}
            placeholder={isX402 ? t("비밀번호로 서명 승인", "Password to approve signing") : t("비밀번호로 승인", "Password to approve")}
            onEnter={() => void resolve(true)} />
        </fieldset>
        {error && <p role="alert" className="text-sm text-danger break-all">{error}</p>}
        <div className="grid grid-cols-[1fr_1.8fr] gap-2.5">
          <button type="button" onClick={() => resolve(false)} disabled={busy} className={cn(secondaryBtn, "h-11")}>
            {t("거부", "Reject")}
          </button>
          <button type="button" onClick={() => resolve(true)} disabled={!canApprove()} className={primaryBtn}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : isX402 ? <FileSignature size={15} /> : <Lock size={15} />}
            {isX402 ? t("승인하고 서명", "Approve and sign") : t("승인하고 보내기", "Approve and send")}
          </button>
        </div>
      </motion.section>
    </motion.div>
  );
}
