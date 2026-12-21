import { useEffect, useRef } from "react";
import { Loader2, RefreshCw } from "lucide-react";
import { formatBaseUnits } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import type { BalanceChange, SimulationPreview as Preview } from "@/lib/types";

const permanentErrors = new Set([
  "CONTRACT_RECIPIENT", "ETH_BALANCE", "USDC_BALANCE", "CHAIN_ID", "PAUSED", "BLACKLISTED", "INVALID_PAYMENT",
]);

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
      <dt className="text-ink-700">{label}</dt>
      <dd className="num ml-auto min-w-0 break-all text-right text-ink-900">{children}</dd>
    </div>
  );
}

function Change({ change }: { change: BalanceChange }) {
  const { token, role, before, after, decimals, delta } = change;
  if (role === "sender") {
    return (
      <Row label={t(`내 ${token}`, `My ${token}`)}>
        {formatBaseUnits(before, decimals)} → <strong className="font-semibold">{formatBaseUnits(after, decimals)}</strong>
      </Row>
    );
  }
  const value = formatBaseUnits(delta, decimals);
  return (
    <Row label={role === "seller" ? t("판매자", "Seller") : t("받는 사람", "Recipient")}>
      {value.startsWith("-") || value === "—" ? value : `+${value}`} {token}
    </Row>
  );
}

function Changes({ preview, x402 }: { preview: Preview; x402: boolean }) {
  const eth = preview.changes.find((c) => c.role === "sender" && c.token === "ETH");
  const sendsEth = preview.changes.some((c) => c.role === "recipient" && c.token === "ETH");
  return (
    <>
      <h3 className="font-semibold text-md text-ink-900">{t("예상 잔액 변화", "Estimated balance changes")}</h3>
      <dl className="space-y-2">
        {preview.changes.map((change) => <Change key={change.role + change.token} change={change} />)}
        <Row label={x402 ? t("내 네트워크 수수료", "My network fee") : t("예상 수수료", "Estimated fee")}>
          {x402 ? "0" : formatBaseUnits(preview.estimatedFeeWei ?? "", 18)} ETH
        </Row>
        {!x402 && preview.feeCeilingWei != null && preview.feeCeilingWei !== preview.estimatedFeeWei && (
          <Row label={t("최대 수수료", "Maximum fee")}>
            {formatBaseUnits(preview.feeCeilingWei, 18)} ETH
          </Row>
        )}
        {eth && sendsEth && (
          <Row label={t("예상 총차감액", "Estimated total debit")}>
            {formatBaseUnits(eth.delta.replace(/^-/, ""), 18)} ETH
          </Row>
        )}
      </dl>
      {x402 && <p className="text-ink-500">{t("정산할 때 잔액이 줄고 판매자가 수수료를 부담합니다.",
        "Your balance changes at settlement. The seller pays the fee.")}</p>}
    </>
  );
}

export function SimulationPreview({
  simulation, loading, simExpired, error, refresh, onReviewChanged, onSealBlocked, x402 = false, disabled,
}: {
  simulation?: Preview;
  loading: boolean;
  simExpired: boolean;
  error?: string | null;
  refresh: () => void;
  onReviewChanged?: () => void;
  onSealBlocked?: () => void;
  x402?: boolean;
  disabled?: boolean;
}) {
  const sealBlocked = !!error && isSealBlocked(error);
  const reviewChanged = !!error && (error.includes("REVIEW_CHANGED") || error.includes("FEE_EXCEEDED"));
  const sealRef = useRef(onSealBlocked);
  sealRef.current = onSealBlocked;
  const notifiedSeal = useRef<string | null>(null);
  useEffect(() => {
    if (!sealBlocked || !error) {
      notifiedSeal.current = null;
      return;
    }
    if (notifiedSeal.current === error) return;
    notifiedSeal.current = error;
    sealRef.current?.();
  }, [sealBlocked, error]);

  const status = simulation?.status;
  const canRetry = error
    ? !sealBlocked
    : simExpired || (status === "unavailable" && !permanentErrors.has(simulation?.errorCode ?? ""));
  const fallback = status === "failed"
    ? t("거래를 실행할 수 없습니다.", "This transaction would fail.")
    : status === "mismatch"
      ? t("예상한 금액과 실제 잔액 변화가 다릅니다.", "The balance changes differ from the expected amount.")
      : t("거래를 확인하지 못했습니다.", "Couldn't verify the transaction.");
  const message = sealBlocked
    ? t("설정 보호를 먼저 확인해야 거래를 미리 볼 수 있습니다.", "Review settings protection first to preview this transaction.")
    : reviewChanged
      ? t("거래 정보나 주소 확인 결과가 바뀌었습니다. 다시 확인하십시오.", "Transaction or address details changed. Check again.")
      : error
        ? t("미리보기를 불러오지 못했습니다. 다시 확인하십시오.", "Couldn't load the preview. Check again.")
        : simExpired
          ? t("미리보기가 만료되었습니다. 잔액과 수수료를 다시 확인하십시오.", "Preview expired. Check the balance and fee again.")
          : simulation?.detail || fallback;
  const retryAction = reviewChanged && onReviewChanged ? onReviewChanged : refresh;
  return (
    <section aria-live="polite" className="space-y-2.5 rounded-[var(--radius-card)] bg-surface px-4 py-3.5 text-sm">
      {loading ? (
        <p className="flex items-center gap-2 text-ink-700">
          <Loader2 size={14} className="animate-spin" />
          {t("잔액 변화를 확인하고 있습니다.", "Checking balance changes…")}
        </p>
      ) : !error && simulation && status === "ok" && !simExpired ? (
        <Changes preview={simulation} x402={x402} />
      ) : (
        <>
          <p className="break-words text-danger">{message}</p>
          {sealBlocked && onSealBlocked && (
            <button type="button" disabled={disabled} onClick={onSealBlocked}
              className="inline-flex items-center gap-1.5 font-medium text-ink-900 underline">
              {t("설정 보호 확인", "Review settings protection")}
            </button>
          )}
          {canRetry && (
            <button type="button" disabled={disabled} onClick={retryAction}
              className="inline-flex items-center gap-1.5 font-medium text-ink-900">
              <RefreshCw size={13} />{t("다시 확인", "Check again")}
            </button>
          )}
        </>
      )}
    </section>
  );
}
