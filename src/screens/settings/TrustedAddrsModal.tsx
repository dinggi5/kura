// 체인별 학습된 신뢰 주소 조회 및 철회 모달.

import { useEffect, useState } from "react";
import { motion } from "framer-motion";
import { ShieldCheck, Trash2, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { modalCard, modalOverlay } from "@/components/ui";
import { t } from "@/lib/i18n";

export function TrustedAddrsModal({
  chainName,
  addrs,
  error,
  onRevoke,
  onClose,
}: {
  chainName: string;
  addrs: string[];
  error: string | null;
  onRevoke: (addr: string) => Promise<void>;
  onClose: () => void;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  useEffect(() => {
    setConfirming(null);
  }, [chainName]);

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      onClick={onClose}
      className={modalOverlay}
    >
      <motion.section
        initial={{ scale: 0.9, opacity: 0, y: 12 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.95, opacity: 0 }}
        transition={{ type: "spring", stiffness: 340, damping: 24 }}
        onClick={(e) => e.stopPropagation()}
        className={cn(modalCard, "px-7 py-6")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[11px] tracking-[0.04em] text-[var(--color-accent)]">
            <ShieldCheck size={13} />
            {t(`신뢰 주소 · ${chainName}`, `Trusted addresses · ${chainName}`)}
          </span>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("닫기", "Close")}
            className="p-1 text-[var(--color-ink-300)] hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors"
          >
            <X size={14} />
          </button>
        </div>
        <p className="mt-3 text-[12px] leading-relaxed text-[var(--color-ink-500)]">
          {t(
            "비번으로 승인하면 자동으로 학습돼요. 철회하면 다음 결제 때 다시 비번을 받아요.",
            "Approving with your password adds an address here. Remove one and the next payment to it asks again.",
          )}
        </p>
        {error && <p className="mt-2.5 text-[11px] leading-snug text-red-500">{error}</p>}

        {addrs.length === 0 ? (
          <p className="mt-5 mb-1 text-[12px] text-[var(--color-ink-300)]">
            {t(
              "학습된 신뢰 주소가 없어요. 비번으로 승인하면 자동으로 추가돼요.",
              "No trusted addresses on this network. Approving with your password adds them.",
            )}
          </p>
        ) : (
          <ul className="mt-4 max-h-72 overflow-y-auto space-y-0.5 -mx-2">
            {addrs.map((addr) => (
              <li
                key={addr}
                className="flex items-center justify-between gap-2 rounded-lg px-2 py-2 hover:bg-[var(--color-ivory-200)] dark:hover:bg-[var(--color-night-700)]/50 transition-colors"
              >
                <span className="num font-mono text-[12px] text-[var(--color-ink-500)]" title={addr}>
                  {shortenAddress(addr)}
                </span>
                {confirming === addr ? (
                  <span className="flex items-center gap-2 shrink-0">
                    <span className="text-[11px] text-[var(--color-ink-500)]">{t("철회할까요?", "Remove it?")}</span>
                    <button
                      type="button"
                      onClick={() => {
                        setConfirming(null);
                        void onRevoke(addr);
                      }}
                      className="text-[11px] font-medium text-red-500 hover:underline"
                    >
                      {t("철회", "Remove")}
                    </button>
                    <button
                      type="button"
                      onClick={() => setConfirming(null)}
                      className="text-[11px] text-[var(--color-ink-300)] hover:underline"
                    >
                      {t("취소", "Cancel")}
                    </button>
                  </span>
                ) : (
                  <button
                    type="button"
                    onClick={() => setConfirming(addr)}
                    aria-label={t(
                      `${shortenAddress(addr)} 철회`,
                      `Remove ${shortenAddress(addr)}`,
                    )}
                    title={t("신뢰 주소에서 철회", "Remove from trusted addresses")}
                    className="shrink-0 p-1 rounded-md text-[var(--color-ink-300)] hover:text-red-500 transition-colors"
                  >
                    <Trash2 size={13} />
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </motion.section>
    </motion.div>
  );
}
