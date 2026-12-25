// 팝오버(420px) 전용 주소록 모달 — 공용 본문(AddressBookContent)을 모달 카드로 감싼다.

import { useRef } from "react";
import { motion } from "framer-motion";
import { BookUser, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { modalCard, modalOverlay, useDialogFocus } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { TrustedSeller } from "@/lib/types";
import { AddressBookContent } from "./AddressBookContent";

export function AddressBookModal({
  chainName,
  trustedAddrs,
  trustedSellers,
  error,
  setError,
  onRevoke,
  onRevokeSeller,
  onClose,
}: {
  chainName: string;
  trustedAddrs: string[];
  trustedSellers: TrustedSeller[];
  error: string | null;
  setError: (error: string | null) => void;
  onRevoke: (addr: string) => Promise<void>;
  onRevokeSeller: (origin: string, payTo: string) => Promise<void>;
  onClose: () => void;
}) {
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const escapeStateRef = useRef<(() => boolean) | null>(null);

  const dialogRef = useDialogFocus(() => {
    if (escapeStateRef.current?.()) return;
    onClose();
  });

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
        aria-label={t(`주소록 · ${chainName}`, `Address book · ${chainName}`)}
        initial={{ scale: 0.96, opacity: 0, y: 10 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        onClick={(e) => e.stopPropagation()}
        className={cn(modalCard, "px-7 py-6 outline-none")}
      >
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-sm font-medium text-ink-900">
            <BookUser size={14} />
            {t(`주소록 · ${chainName}`, `Address book · ${chainName}`)}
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

        <AddressBookContent
          chainName={chainName}
          trustedAddrs={trustedAddrs}
          trustedSellers={trustedSellers}
          error={error}
          setError={setError}
          onRevoke={onRevoke}
          onRevokeSeller={onRevokeSeller}
          fallbackFocusRef={closeBtnRef}
          onEscapeStateRef={escapeStateRef}
        />
      </motion.section>
    </motion.div>
  );
}
