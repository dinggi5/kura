// 워커 규칙·예산 시트의 공용 모달 틀 — 처리 중에는 닫히지 않고, 열려 있는 동안 언어 변경 리로드를 미룬다.

import { useEffect, type ReactNode } from "react";
import { motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { holdLangReload } from "@/lib/i18n";
import { CloseButton, modalCard, modalOverlay, useDialogFocus } from "@/components/ui";

export function WorkerSheetFrame({ title, busy = false, onClose, children }: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const close = () => { if (!busy) onClose(); };
  const ref = useDialogFocus(close);
  useEffect(() => holdLangReload(), []);
  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={(e) => { if (e.target === e.currentTarget) close(); }}
      className={modalOverlay}
    >
      <motion.section
        ref={ref}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        initial={{ opacity: 0, y: 8 }}
        animate={{ opacity: 1, y: 0 }}
        exit={{ opacity: 0, y: 8 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        className={cn(modalCard, "max-w-[440px] px-6 py-6 outline-none")}
      >
        <CloseButton onClose={close} disabled={busy} />
        <h2 className="pr-8 text-lg font-semibold tracking-tight text-ink-900">{title}</h2>
        <div className="mt-5">{children}</div>
      </motion.section>
    </motion.div>
  );
}
