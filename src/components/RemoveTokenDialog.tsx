// 토큰 제거 확인 팝업 — 홈 토큰 목록·토큰 추가 시트 공용.
// useDialogFocus 스택으로 중첩 모달 Escape 격리·포커스 트랩·복원을 보장한다.

import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, secondaryBtn, useDialogFocus } from "@/components/ui";

export function RemoveTokenDialog({
  symbol,
  busy = false,
  error,
  onCancel,
  onConfirm,
}: {
  symbol: string;
  busy?: boolean;
  error?: string | null;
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
        aria-label={t("토큰 제거", "Remove token")}
        className={cn(modalCard, "px-6 py-6 outline-none")}
      >
        <p className="text-md font-semibold text-ink-900">
          {t(`${symbol} 토큰을 제거하시겠습니까?`, `Remove ${symbol}?`)}
        </p>
        <p className="mt-2 text-md leading-relaxed text-ink-500">
          {t(
            `${symbol} 토큰을 홈 목록에서 제거합니다. 보유 중인 온체인 자산에는 영향이 없습니다.`,
            `Remove ${symbol} from your token list. Your on-chain balance is unaffected.`,
          )}
        </p>
        {error && <p role="alert" className="mt-3 text-sm text-danger break-words">{error}</p>}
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
            {t("제거", "Remove")}
          </button>
        </div>
      </section>
    </div>
  );
}
