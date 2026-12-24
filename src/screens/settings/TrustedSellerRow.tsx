// x402 허용 판매자((origin, pay_to) 결합 쌍) 한 줄과 철회 확인.

import { ShieldCheck, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { TrustedSeller } from "@/lib/types";

export function TrustedSellerRow({
  seller,
  chainName,
  confirming,
  busy,
  actionRef,
  onAskRemove,
  onConfirmRemove,
  onCancel,
}: {
  seller: TrustedSeller;
  chainName: string;
  confirming: boolean;
  busy: boolean;
  actionRef?: (el: HTMLButtonElement | null) => void;
  onAskRemove: () => void;
  onConfirmRemove: () => void;
  onCancel: () => void;
}) {
  return (
    <li
      className={cn(
        "flex items-center justify-between gap-2 rounded-[var(--radius-control)] px-2.5 py-2 hover:bg-surface transition-colors",
        confirming && "flex-col items-stretch bg-surface",
      )}
    >
      <span className="min-w-0 flex flex-col">
        <span className="flex items-center gap-1.5 text-sm text-ink-900">
          <bdi className="font-mono truncate" title={seller.origin}>{seller.origin}</bdi>
          <ShieldCheck size={13} className="shrink-0 text-ok" aria-label={t("허용 판매자", "Allowed seller")} />
        </span>
        <span
          dir="ltr"
          className="num font-mono text-sm break-all text-ink-500 select-text"
          title={seller.pay_to}
        >
          {confirming ? seller.pay_to : shortenAddress(seller.pay_to)}
        </span>
      </span>
      {confirming ? (
        <span className="flex items-center justify-end gap-2.5">
          <span className="text-sm text-ink-500">
            {t("허용을 철회하시겠습니까?", "Remove allowance?")}
          </span>
          <button
            type="button"
            disabled={busy}
            aria-label={t(
              `${chainName} 허용 판매자 ${seller.origin} 철회 확인`,
              `Confirm removing ${seller.origin} on ${chainName}`,
            )}
            onClick={onConfirmRemove}
            className="text-sm font-medium text-danger hover:underline disabled:opacity-45"
          >
            {t("철회", "Remove")}
          </button>
          <button type="button" autoFocus onClick={onCancel} className="text-sm text-ink-500 hover:underline">
            {t("취소", "Cancel")}
          </button>
        </span>
      ) : (
        <button
          ref={actionRef}
          type="button"
          disabled={busy}
          onClick={onAskRemove}
          aria-label={t(
            `${chainName} 허용 판매자 ${seller.origin} 철회`,
            `Remove ${seller.origin} on ${chainName}`,
          )}
          title={t("허용 철회", "Remove allowance")}
          className="shrink-0 p-1.5 rounded-[var(--radius-control)] text-ink-500 hover:text-danger transition-colors disabled:opacity-45"
        >
          <Trash2 size={14} />
        </button>
      )}
    </li>
  );
}
