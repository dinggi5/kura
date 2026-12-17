// 체인별 학습된 신뢰 주소 조회 및 철회 모달.

import { useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import { ShieldCheck, Trash2, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { modalCard, modalOverlay, useDialogFocus } from "@/components/ui";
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
  const [revoking, setRevoking] = useState<string | null>(null);
  const [focusTarget, setFocusTarget] = useState<
    { kind: "cancel"; addr: string } | { kind: "after"; addr: string; index: number } | null
  >(null);
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const revokeBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const addrsRef = useRef(addrs);
  addrsRef.current = addrs;

  function cancelConfirm(addr: string) {
    setConfirming(null);
    setFocusTarget({ kind: "cancel", addr });
  }

  async function confirmRevoke(addr: string, index: number) {
    if (revoking) return;
    setConfirming(null);
    setRevoking(addr);
    try {
      await onRevoke(addr);
    } finally {
      setRevoking(null);
      setFocusTarget({ kind: "after", addr, index });
    }
  }

  const dialogRef = useDialogFocus(() => {
    if (confirming) {
      cancelConfirm(confirming);
      return;
    }
    onClose();
  });
  useEffect(() => {
    setConfirming(null);
    setFocusTarget(null);
  }, [chainName]);
  useEffect(() => {
    if (!focusTarget) return;
    if (focusTarget.kind === "cancel") {
      if (confirming === focusTarget.addr) return;
      const el = revokeBtnRefs.current.get(focusTarget.addr) ?? closeBtnRef.current;
      if (el && !el.closest("[inert]")) el.focus();
      setFocusTarget(null);
      return;
    }
    const target = focusTarget;
    const frame = requestAnimationFrame(() => {
      setFocusTarget(null);
      const list = addrsRef.current;
      const btn = list.includes(target.addr)
        ? revokeBtnRefs.current.get(target.addr)
        : revokeBtnRefs.current.get(list[target.index] ?? list[target.index - 1] ?? "");
      const el = btn ?? closeBtnRef.current;
      if (el && !el.closest("[inert]")) el.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [focusTarget, confirming, addrs]);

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
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t(`신뢰 주소 · ${chainName}`, `Trusted addresses · ${chainName}`)}
        initial={{ scale: 0.96, opacity: 0, y: 10 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        onClick={(e) => e.stopPropagation()}
        className={cn(modalCard, "px-7 py-6 outline-none")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-sm font-medium text-ok">
            <ShieldCheck size={14} />
            {t(`신뢰 주소 · ${chainName}`, `Trusted addresses · ${chainName}`)}
          </span>
          <button
            ref={closeBtnRef}
            type="button"
            onClick={onClose}
            aria-label={t("닫기", "Close")}
            className="p-1.5 rounded-full text-ink-500 hover:text-ink-900 hover:bg-surface transition-colors"
          >
            <X size={14} />
          </button>
        </div>
        <p className="mt-3 text-sm leading-relaxed text-ink-500">
          {t(
            "비번으로 승인하면 자동으로 학습돼요. 철회하면 다음 결제 때 다시 비번을 받아요.",
            "Approving with your password adds an address here. Remove one and the next payment to it asks again.",
          )}
        </p>
        {error && <p role="alert" className="mt-2.5 text-sm leading-snug text-danger">{error}</p>}

        {addrs.length === 0 ? (
          <p className="mt-5 mb-1 text-sm text-ink-500">
            {t(
              "학습된 신뢰 주소가 없어요. 비번으로 승인하면 자동으로 추가돼요.",
              "No trusted addresses on this network. Approving with your password adds them.",
            )}
          </p>
        ) : (
          <ul className="mt-4 max-h-72 overflow-y-auto flex flex-col gap-1 -mx-2">
            {addrs.map((addr, index) => (
              <li
                key={addr}
                className={cn("flex items-center justify-between gap-2 rounded-[var(--radius-control)] px-2.5 py-2 hover:bg-surface transition-colors",
                  confirming === addr && "flex-col items-stretch bg-surface")}
              >
                <span dir="ltr" className="num font-mono text-sm break-all text-ink-700 select-text" title={addr}>
                  {confirming === addr ? addr : shortenAddress(addr)}
                </span>
                {confirming === addr ? (
                  <span className="flex items-center justify-end gap-2.5">
                    <span className="text-sm text-ink-500">{t("철회할까요?", "Remove it?")}</span>
                    <button
                      type="button"
                      disabled={revoking !== null}
                      aria-label={t(`${chainName} 신뢰 주소 ${addr} 철회 확인`, `Confirm removal of ${addr} on ${chainName}`)}
                      onClick={() => void confirmRevoke(addr, index)}
                      className="text-sm font-medium text-danger hover:underline disabled:opacity-45"
                    >
                      {t("철회", "Remove")}
                    </button>
                    <button
                      type="button"
                      autoFocus
                      onClick={() => cancelConfirm(addr)}
                      className="text-sm text-ink-500 hover:underline"
                    >
                      {t("취소", "Cancel")}
                    </button>
                  </span>
                ) : (
                  <button
                    ref={(el) => {
                      if (el) revokeBtnRefs.current.set(addr, el);
                      else revokeBtnRefs.current.delete(addr);
                    }}
                    type="button"
                    disabled={revoking !== null}
                    onClick={() => setConfirming(addr)}
                    aria-label={t(`${chainName} 신뢰 주소 ${addr} 철회`, `Remove ${addr} on ${chainName}`)}
                    title={t("신뢰 주소에서 철회", "Remove from trusted addresses")}
                    className="shrink-0 p-1.5 rounded-[var(--radius-control)] text-ink-500 hover:text-danger transition-colors disabled:opacity-45"
                  >
                    <Trash2 size={14} />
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
