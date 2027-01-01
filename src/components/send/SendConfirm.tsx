import { useEffect, useRef, useState } from "react";
import { Lock } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { fmtExact } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { useSimilarAddress } from "@/lib/useSimilarAddress";
import { useSimulation, type SendIntent } from "@/lib/useSimulation";
import { primaryBtn, PwInput } from "../ui";
import { SimilarAddressAlert } from "../SimilarAddressAlert";
import { SimulationPreview } from "../SimulationPreview";

export function SendConfirm({ intent, similar, error, onSealBlocked, onSend }: {
  intent: SendIntent;
  similar: ReturnType<typeof useSimilarAddress>;
  error: string | null;
  onSealBlocked: () => void;
  onSend: (password: string, reviewId: string, maxFeeWei: string) => Promise<void>;
}) {
  const [password, setPassword] = useState("");
  const [changedNotice, setChangedNotice] = useState(false);
  const busy = useRef(false);
  const amount = fmtExact(intent.amount);
  const toName = useAddressBook().nameOf(intent.to);
  const { similarCheck, needsAddrConfirm, addrConfirmed, setAddrConfirmed } = similar;
  const addressReviewId = similarCheck?.review_id;
  const preview = useSimulation(
    addressReviewId ? { ...intent, addressReviewId } : null,
    similar.queryKey,
  );
  const reviewId = preview.simulation?.reviewId;
  const maxFeeWei = preview.simulation?.feeCeilingWei;
  const previewReady = preview.canSubmit() && !!reviewId && !!maxFeeWei;
  const retried = useRef(false);
  useEffect(() => {
    setPassword("");
  }, [addressReviewId]);

  function refreshAll() {
    setPassword("");
    setAddrConfirmed(false);
    similar.refresh();
    preview.refresh();
  }

  useEffect(() => {
    if (!preview.error) return;
    if (!preview.error.includes("REVIEW_CHANGED") && !preview.error.includes("FEE_EXCEEDED")) return;
    setPassword("");
    setAddrConfirmed(false);
    if (retried.current) return;
    retried.current = true;
    setChangedNotice(true);
    similar.refresh();
    preview.refresh();
  }, [preview.error]);

  function canSend() {
    return !!password && !busy.current && !!addressReviewId && previewReady &&
      (!needsAddrConfirm || addrConfirmed);
  }

  async function submit() {
    if (!canSend() || !reviewId || !maxFeeWei) return;
    busy.current = true;
    setPassword("");
    try {
      await onSend(password, reviewId, maxFeeWei);
    } finally {
      busy.current = false;
    }
  }

  function refresh() {
    setPassword("");
    setAddrConfirmed(false);
    preview.refresh();
  }

  return (
    <div className="mt-5 space-y-4">
      <div className="flex flex-wrap items-baseline justify-center gap-2 break-all">
        <span className={cn("balance num text-ink-900", amount.length > 7 ? "text-lg" : "text-hero")}>{amount}</span>
        <span className="text-md font-medium text-ink-700">{intent.token}</span>
      </div>
      {intent.tokenAddress && (
        <div className="space-y-1 text-sm">
          <p className="text-ink-500">{t("토큰 계약", "Token contract")}</p>
          <p dir="ltr" className="font-mono break-all text-ink-900 select-text">{intent.tokenAddress}</p>
        </div>
      )}
      {error && <p role="alert" className="text-sm text-danger break-all">{error}</p>}
      {!error && changedNotice && !preview.error && (
        <p role="alert" className="text-sm text-danger">
          {t("송금 정보나 수수료가 바뀌었습니다. 새 미리보기를 확인하십시오.",
            "Transfer details or fees changed. Review the new preview.")}
        </p>
      )}
      {addressReviewId && similarCheck ? (
        <>
          {needsAddrConfirm ? (
            <SimilarAddressAlert address={intent.to} matches={similarCheck.matches} unreadable={similarCheck.unreadable}
              confirmed={addrConfirmed} onConfirm={setAddrConfirmed} />
          ) : (
            <div className="space-y-1 text-sm">
              <p className="text-ink-500">{t("받는 주소", "Recipient address")}</p>
              {toName && <p className="text-ink-900"><bdi>{toName}</bdi></p>}
              <p dir="ltr" className="font-mono break-all text-ink-900 select-text">{intent.to}</p>
            </div>
          )}
          <div className="rounded-[var(--radius-card)] border border-line">
            <SimulationPreview {...preview} refresh={refresh} onReviewChanged={refreshAll} onSealBlocked={onSealBlocked} />
          </div>
          {intent.tokenAddress && (
            <p className="text-sm text-ink-500">
              {t("전송 수수료를 떼는 토큰은 받는 금액이 더 적을 수 있습니다.",
                "If the token charges a transfer fee, the recipient may get less.")}
            </p>
          )}
          <fieldset disabled={!previewReady}>
            <PwInput value={password} onChange={setPassword} placeholder={t("비밀번호", "Password")} onEnter={submit} />
          </fieldset>
        </>
      ) : similar.failed ? (
        <button type="button" className="text-sm text-danger underline" onClick={similar.refresh}>
          {t("주소를 확인하지 못했습니다. 다시 확인", "Couldn't check this address. Check again")}
        </button>
      ) : <p className="text-sm text-ink-500">{t("주소 확인 중…", "Checking address…")}</p>}
      <button type="button" onClick={submit} disabled={!canSend()} className={primaryBtn}>
        <Lock size={15} />{t("보내기", "Send")}
      </button>
    </div>
  );
}
