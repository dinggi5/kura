import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Bot, FileSignature, Loader2, Lock } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { inspectResourceOrigin } from "@/lib/domain";
import { fmtCountdown, fmtExact, parseBaseUnits, secsLeft } from "@/lib/format";
import type { Account, Balances, PaymentRequest, PaymentResult } from "@/lib/types";
import { isSealBlocked } from "@/lib/seal";
import { holdLangReload, t } from "@/lib/i18n";
import { useReviewQuery } from "@/lib/useReviewQuery";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus, PwInput } from "./ui";
import { ApprovalFacts } from "./approval/ApprovalFacts";
import { ProjectBudgetPicker, useProjectBudget } from "./approval/ProjectBudgetPicker";
import { RiskWarnings } from "./approval/RiskWarnings";
import { TrustSellerOption } from "./approval/TrustSellerOption";
import { useApprovalData } from "./approval/useApprovalData";
import { useRequestAgent } from "./approval/useRequestAgent";
import { SimilarAddressAlert } from "./SimilarAddressAlert";
import { SimulationPreview } from "./SimulationPreview";
import { SendUnknownView } from "./send/SendResultViews";

export function PaymentApprovalModal({
  request, locked, balances, accounts, activeAccount, activeAddress, onResolved, onSealBlocked, onHoldUnknown, simulationBlocked, spendRecovered, reviewChanged,
}: {
  request: PaymentRequest;
  locked: boolean;
  balances: Balances | null;
  accounts: Account[];
  activeAccount: number;
  activeAddress: string;
  onResolved: () => void;
  onSealBlocked: () => void;
  onHoldUnknown?: () => void;
  simulationBlocked: boolean;
  spendRecovered?: boolean;
  reviewChanged: boolean;
}) {
  const chain = useChain();
  const dialogRef = useDialogFocus();
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [unknownTx, setUnknownTx] = useState<{
    txHash: string; explorerName: string; explorerTx: string;
  } | null>(null);
  useEffect(() => (unknownTx ? holdLangReload() : undefined), [unknownTx]);
  useEffect(() => {
    if (unknownTx) dialogRef.current?.focus();
  }, [unknownTx, dialogRef]);
  const [remaining, setRemaining] = useState(() => secsLeft(request.created));
  useEffect(() => {
    const h = setInterval(() => setRemaining(secsLeft(request.created)), 1000);
    return () => clearInterval(h);
  }, [request.created]);

  const isX402 = request.kind === "x402";
  const isTransfer = !isX402;
  const chainMismatch = !!request.chain_id && request.chain_id !== chain.id;
  // 백엔드 ensure_request_account 규칙과 동일: 미각인 요청은 계정 0만, 각인 요청은 인덱스·주소 모두 일치해야 한다.
  const reqFrom = request.from?.trim() ?? "";
  const accountMismatch = reqFrom
    ? (request.account ?? 0) !== activeAccount || reqFrom.toLowerCase() !== activeAddress.toLowerCase()
    : activeAccount !== 0;
  const tokenOk = isX402 ? request.token === "USDC" :
    (!request.kind || request.kind === "transfer") && ["USDC", "ETH"].includes(request.token);
  const decimals = request.token === "ETH" ? 18 : 6;
  const need = parseBaseUnits(request.amount, decimals);
  const have = parseBaseUnits(request.token === "ETH" ? balances?.eth : balances?.usdc, decimals);
  const insufficient = !chainMismatch && !accountMismatch && need != null && have != null && need > have;
  const valid = tokenOk && !chainMismatch && !accountMismatch && remaining > 0;
  const data = useApprovalData(request, valid && !unknownTx);
  const { password, setPassword, report, riskReady, needsAddrConfirm, addrConfirmed, preview } = data;
  const [trustSeller, setTrustSeller] = useState(false);
  const originInfo = isX402 ? inspectResourceOrigin(request.resource) : null;
  const showTrust = riskReady && !data.unreadable && !data.risks.some((r) => r.kind === "pay_to_changed");
  const trustedQuery = useReviewQuery<boolean>(
    isX402 ? "is_trusted_seller" : "is_trusted_addr",
    showTrust && !chainMismatch && !accountMismatch
      ? (isX402 ? { resource: request.resource ?? "", to: request.to } : { to: request.to })
      : null,
    String(chain.id),
  );
  const trustBlockedByRisk = data.risks.some((r) =>
    r.kind === "tainted" ||
    r.kind === "pay_to_changed" ||
    (r.kind === "unverified" && (
      isX402
        ? ["resource", "owner", "history", "trusted", "taint"].includes(r.what)
        : ["owner", "trusted", "taint"].includes(r.what)
    )),
  );
  const { who, withProject, open } = useRequestAgent(request, valid && !unknownTx);
  const budget = useProjectBudget(request.amount, open, () => setPassword(""));
  const projectOpening = withProject && budget.mode === "project";
  const canShowTrustOption = riskReady && valid && !chainMismatch && !accountMismatch && !data.unreadable &&
    trustedQuery.data === false && !trustBlockedByRisk && (!isX402 || originInfo !== null);
  const canTrustSubmit = canShowTrustOption && !(isX402 && originInfo?.isIdn) && !projectOpening;
  useEffect(() => {
    setTrustSeller(false);
  }, [report?.review_id, data.changed]);
  useEffect(() => {
    if (projectOpening) setTrustSeller(false);
  }, [projectOpening]);
  const previewReviewId = preview.simulation?.reviewId ?? undefined;
  const maxFeeWei = preview.simulation?.feeCeilingWei ?? undefined;
  const previewReady = preview.canSubmit() && (!isTransfer || (Boolean(previewReviewId) && Boolean(maxFeeWei)));
  const notifiedSeal = useRef<string | null>(null);
  useEffect(() => {
    const err = data.riskError;
    if (!err || !isSealBlocked(err)) {
      notifiedSeal.current = null;
      return;
    }
    if (notifiedSeal.current === err) return;
    notifiedSeal.current = err;
    onSealBlocked();
  }, [data.riskError, onSealBlocked]);

  function canApprove() {
    return Boolean(password) && !busy && !busyRef.current && !locked && valid && !insufficient &&
      secsLeft(request.created) > 0 && riskReady && previewReady &&
      (!needsAddrConfirm || addrConfirmed) && !(withProject && budget.bad);
  }

  async function resolve(approve: boolean) {
    if (busyRef.current || (approve && (!canApprove() || !report))) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setPassword("");
    try {
      if (approve) {
        const result = await invoke<PaymentResult>("approve_payment", {
          id: request.id,
          password,
          reviewId: report!.review_id,
          addressConfirmed: addrConfirmed,
          maxFeeWei: isTransfer ? maxFeeWei : undefined,
          previewReviewId: isTransfer ? previewReviewId : undefined,
          projectBudget: withProject ? budget.value : undefined,
          trustSeller: canTrustSubmit && trustSeller ? true : undefined,
        });
        if (result?.status === "unknown") {
          setUnknownTx({
            txHash: result.tx_hash ?? "",
            explorerName: chain.explorerName,
            explorerTx: chain.explorerTx,
          });
          onHoldUnknown?.();
          busyRef.current = false;
          setBusy(false);
          return;
        }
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
        setError(t("최종 거래 검사를 통과하지 못했습니다. 새 미리보기를 확인하십시오.",
          "The final transaction check failed. Review the new preview."));
      } else if (isSealBlocked(e)) onSealBlocked();
      else setError(String(e));
      busyRef.current = false;
      setBusy(false);
    }
  }

  if (unknownTx) {
    return (
      <motion.div initial={{ opacity: 0 }} animate={{ opacity: 1 }} className={modalOverlay}>
        <motion.section ref={dialogRef} tabIndex={-1} role="dialog" aria-modal="true"
          aria-label={t("결제 결과 확인 필요", "Payment outcome unconfirmed")}
          className={cn(modalCard, "p-6 outline-none")}>
          <header className="flex items-center justify-between text-sm">
            <span className="flex items-center gap-1.5 font-medium text-danger">
              <Bot size={14} />
              {t("AI 결제 확인 필요", "AI payment unconfirmed")}
            </span>
          </header>
          <SendUnknownView
            amount={request.amount}
            token={request.token}
            txHash={unknownTx.txHash}
            explorerName={unknownTx.explorerName}
            explorerTx={unknownTx.explorerTx}
            onSent={onResolved}
          />
        </motion.section>
      </motion.div>
    );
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
        <ApprovalFacts request={request} who={who} accounts={accounts} chainMismatch={chainMismatch}
          accountMismatch={accountMismatch} showTrust={showTrust} trusted={trustedQuery.data ?? null} originInfo={originInfo} />
        {locked && <p className="text-sm text-danger">{t("긴급 잠금을 먼저 해제하십시오.", "Turn off emergency lock first.")}</p>}
        {!tokenOk && <p className="text-sm text-danger">{t("지원하지 않는 결제 방식 또는 토큰입니다.", "Unsupported payment type or token.")}</p>}
        {insufficient && <p className="text-sm text-danger">{t(`${request.token} 잔액이 부족합니다.`, `Insufficient ${request.token} balance.`)}</p>}
        {(data.changed || reviewChanged) && <p role="alert" className="text-sm text-danger">
          {t("결제 정보나 수수료가 바뀌었습니다. 새 미리보기를 확인하십시오.", "Payment details or fees changed. Review the new preview.")}
        </p>}
        {simulationBlocked && <p role="alert" className="text-sm text-danger">
          {t("자율 결제 검사를 통과하지 못했습니다. 미리보기를 확인하십시오.", "The autopay check failed. Review the preview.")}
        </p>}
        {spendRecovered && <p role="alert" className="text-sm text-danger">
          {t("사용액 장부가 앱 밖에서 바뀌어 거래 내역으로 오늘 사용액을 다시 셌습니다. 오늘은 자동 승인 없이 직접 승인한 결제만 진행합니다.",
            "The spending ledger was changed outside the app, so today's spending was recounted from your activity. Only payments you approve yourself go through today.")}
        </p>}
        {valid && !riskReady && (data.riskFailed ? (
          <div role="alert" className="space-y-2 text-sm text-danger">
            <p>{t("결제 위험을 확인하지 못했습니다.", "Couldn't check payment risks.")}</p>
            <button type="button" onClick={() => data.refreshReview(false)} className="underline">{t("다시 확인", "Check again")}</button>
          </div>
        ) : <p className="text-sm text-ink-500">{t("결제 정보를 확인하고 있습니다.", "Checking payment details…")}</p>)}
        {riskReady && <>
          <RiskWarnings risks={data.risks} request={request} />
          <SimilarAddressAlert address={request.to.trim()} matches={data.matches} unreadable={data.unreadable}
            confirmed={addrConfirmed} onConfirm={data.setAddrConfirmed} disabled={busy} />
          <SimulationPreview
            {...preview}
            onReviewChanged={() => data.refreshReview()}
            onSealBlocked={onSealBlocked}
            x402={isX402}
            disabled={busy}
          />
          {withProject && who && <ProjectBudgetPicker project={who.project} open={open} state={budget} busy={busy} />}
          {canShowTrustOption && (
            <TrustSellerOption
              isX402={isX402}
              origin={originInfo?.origin ?? null}
              to={request.to.trim()}
              isIdn={Boolean(originInfo?.isIdn)}
              blockedByProject={projectOpening}
              checked={trustSeller}
              disabled={busy || locked}
              onChange={setTrustSeller}
            />
          )}
        </>}
        <fieldset disabled={busy || locked || !valid || !riskReady || !previewReady}>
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
