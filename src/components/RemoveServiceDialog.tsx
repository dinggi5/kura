// 사용자 추가 x402 서비스 삭제 확인 팝업.

import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, secondaryBtn, useDialogFocus } from "@/components/ui";

export function RemoveServiceDialog({
  name,
  busy = false,
  onCancel,
  onConfirm,
}: {
  name: string;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const dialogRef = useDialogFocus(() => {
    if (!busy) onCancel();
  });

  return (
    <div
      className={modalOverlay}
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onCancel();
      }}
    >
      <section
        ref={dialogRef}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-label={t("서비스 삭제", "Remove service")}
        className={cn(modalCard, "px-6 py-6 outline-none")}
      >
        <p className="text-md font-semibold text-ink-900">
          {t(`«${name}» 서비스를 목록에서 삭제하시겠습니까?`, `Remove "${name}" from your list?`)}
        </p>
        <p className="mt-2 text-md leading-relaxed text-ink-500">
          {t(
            "로컬 서비스 목록에서만 지워지며 기존 거래 내역이나 신뢰 설정에는 영향이 없습니다.",
            "Removed from your local service list only. Past history and trust settings are unaffected.",
          )}
        </p>
        <div className="mt-5 grid grid-cols-2 gap-2">
          <button
            type="button"
            autoFocus
            disabled={busy}
            className={secondaryBtn}
            onClick={onCancel}
          >
            {t("취소", "Cancel")}
          </button>
          <button
            type="button"
            disabled={busy}
            className={cn(secondaryBtn, "text-danger font-semibold")}
            onClick={onConfirm}
          >
            {t("삭제", "Remove")}
          </button>
        </div>
      </section>
    </div>
  );
}
