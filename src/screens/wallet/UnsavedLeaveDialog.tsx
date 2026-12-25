// 미저장 설정 변경 후 다른 탭으로 이동하려 할 때 띄우는 이탈 확인 다이얼로그.

import { AnimatePresence, motion } from "framer-motion";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, secondaryBtn, useDialogFocus } from "@/components/ui";
import type { AppTab } from "@/components/WindowShell";

function DialogBody({
  target,
  onCancel,
  onDiscard,
}: {
  target: AppTab;
  onCancel: () => void;
  onDiscard: (target: AppTab) => void;
}) {
  const ref = useDialogFocus(onCancel);
  return (
    <motion.div
      className={cn(modalOverlay, "items-center")}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={(e) => {
        if (e.target === e.currentTarget) onCancel();
      }}
    >
      <div
        ref={ref as React.RefObject<HTMLDivElement>}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="unsaved-leave-title"
        className={cn(modalCard, "px-6 py-6 outline-none")}
      >
        <p id="unsaved-leave-title" className="text-md font-semibold text-ink-900">
          {t("저장하지 않은 변경이 있습니다", "You have unsaved changes")}
        </p>
        <p className="mt-2 text-md leading-relaxed text-ink-500">
          {t("지금 떠나면 바꾼 설정이 사라집니다.", "Leaving now discards the settings you changed.")}
        </p>
        <div className="mt-5 grid grid-cols-2 gap-2">
          <button type="button" autoFocus className={secondaryBtn} onClick={onCancel}>
            {t("돌아가기", "Go back")}
          </button>
          <button
            type="button"
            className={cn(secondaryBtn, "text-danger")}
            onClick={() => onDiscard(target)}
          >
            {t("저장하지 않기", "Don't save")}
          </button>
        </div>
      </div>
    </motion.div>
  );
}

export function UnsavedLeaveDialog({
  leaveTo,
  onCancel,
  onDiscard,
}: {
  leaveTo: AppTab | null;
  onCancel: () => void;
  onDiscard: (target: AppTab) => void;
}) {
  return (
    <AnimatePresence>
      {leaveTo && (
        <DialogBody key="unsaved-leave" target={leaveTo} onCancel={onCancel} onDiscard={onDiscard} />
      )}
    </AnimatePresence>
  );
}
