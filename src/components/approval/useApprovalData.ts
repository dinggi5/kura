import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PaymentRequest, RiskReport } from "@/lib/types";
import { paymentKey } from "@/lib/payment";
import { useReviewQuery } from "@/lib/useReviewQuery";
import { useSimulation } from "@/lib/useSimulation";

export function useApprovalData(request: PaymentRequest, enabled: boolean, initialBlock: boolean) {
  const [blocked, setBlocked] = useState(initialBlock);
  const [changed, setChanged] = useState(false);
  const [addrConfirmed, setAddrConfirmed] = useState(false);
  const [password, setPassword] = useState("");
  const scope = paymentKey(request);
  const review = useReviewQuery<RiskReport>("payment_risks", enabled ? { id: request.id } : null, scope);
  const report = review.data;
  const [checked, setChecked] = useState<{ key: string; same: boolean }>();
  useEffect(() => {
    if (!report) return;
    let active = true;
    // payment_risks는 ID로만 조회하므로, 응답 직후 표시 중인 요청과 다시 대조한다.
    invoke<PaymentRequest | null>("get_pending_request").then((current) => {
      if (active) setChecked({ key: review.key, same: !!current && paymentKey(current) === scope });
    }).catch(() => {
      if (active) setChecked({ key: review.key, same: false });
    });
    return () => { active = false; };
  }, [report, review.key, scope]);

  const comparison = checked?.key === review.key ? checked.same : undefined;
  const riskReady = !!(comparison && report?.review_id && report.request_digest && Array.isArray(report.risks));
  const riskFailed = (!review.loading && !report) || comparison === false || (comparison && !riskReady);
  const risks = riskReady ? report!.risks : [];
  const matches = risks.flatMap((r) => r.kind === "similar_address" ? r.matches : []);
  const unreadable = risks.some((r) =>
    (r.kind === "similar_address" && !r.matches.length) ||
    (r.kind === "unverified" && (r.what === "trusted" || r.what === "corpus" || r.what === "owner")),
  );
  const needsAddrConfirm = matches.length > 0 || unreadable;
  const preview = useSimulation(riskReady && !blocked
    ? { id: request.id, requestDigest: report!.request_digest } : null, review.key);

  function reset() {
    setPassword("");
    setAddrConfirmed(false);
  }

  function refreshReview(changed = true) {
    reset();
    setChanged(changed);
    review.refresh();
  }

  // 요청이 없어지거나 계속 바뀔 때 무한 재조회를 막는다.
  const retried = useRef(false);
  useEffect(() => {
    if (!review.error?.includes("REVIEW_CHANGED") && !preview.error?.includes("REVIEW_CHANGED")) return;
    if (retried.current) return;
    retried.current = true;
    refreshReview();
  }, [review.error, preview.error]);

  return {
    password, setPassword, addrConfirmed, setAddrConfirmed, needsAddrConfirm, matches, unreadable,
    riskReady, riskFailed, report, risks, changed, refreshReview, blocked,
    block: () => { reset(); setBlocked(true); },
    preview: {
      ...preview,
      refresh: () => {
        reset();
        setBlocked(false);
        preview.refresh();
      },
    },
  };
}
