// 설정 왼쪽 목록 맨 아래(큰 창) · 설정 하단(팝오버)의 «Kura 종료» 버튼과 확인 다이얼로그.

import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence, motion } from "framer-motion";
import { LogOut } from "lucide-react";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, secondaryBtn, useDialogFocus } from "@/components/ui";
import type { PaymentRequest } from "@/lib/types";

function QuitConfirmDialog({
  dirty,
  disabled,
  onClose,
}: {
  dirty: boolean;
  disabled: boolean;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(true);
  const [checkFailed, setCheckFailed] = useState(false);
  const [hasApproval, setHasApproval] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busyRef = useRef(false);

  const dialogRef = useDialogFocus(() => {
    if (!busyRef.current) onClose();
  });

  useEffect(() => {
    let alive = true;
    invoke<PaymentRequest | null>("get_pending_request")
      .then((req) => {
        if (!alive) return;
        setHasApproval(req !== null);
        setCheckFailed(false);
        setChecking(false);
      })
      .catch(() => {
        if (!alive) return;
        setHasApproval(false);
        setCheckFailed(true);
        setChecking(false);
      });
    return () => {
      alive = false;
    };
  }, []);

  async function confirmQuit() {
    if (disabled || busyRef.current || checking) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await invoke("quit_app");
    } catch (e) {
      setError(String(e));
      busyRef.current = false;
      setBusy(false);
    }
  }

  const warnings = dirty || hasApproval || checkFailed;

  return (
    <motion.div
      className={cn(modalOverlay, "items-center")}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={(e) => {
        if (e.target === e.currentTarget && !busyRef.current) onClose();
      }}
    >
      <div
        ref={dialogRef as React.RefObject<HTMLDivElement>}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="quit-dialog-title"
        className={cn(modalCard, "max-w-sm px-6 py-6 outline-none")}
      >
        <h3 id="quit-dialog-title" className="text-md font-semibold text-ink-900">
          {t("Kura를 완전히 종료할까요?", "Quit Kura completely?")}
        </h3>
        <p className="mt-2 text-sm leading-relaxed text-ink-500">
          {t(
            "종료하면 AI 결제 요청을 받을 수 없고 열려 있는 자율 결제·프로젝트 예산이 잠깁니다.",
            "You will stop receiving AI payment requests, and any active autopay session or project budget will lock.",
          )}
        </p>
        {checking && (
          <p className="mt-3 text-sm text-ink-500">
            {t("대기 중인 결제 요청을 확인하는 중입니다…", "Checking pending payment requests…")}
          </p>
        )}
        {!checking && warnings && (
          <ul className="mt-3 space-y-1 rounded-[var(--radius-control)] bg-danger-tint px-3.5 py-2.5 text-sm leading-snug text-danger">
            {dirty && (
              <li>
                {t("저장하지 않은 설정 변경이 사라집니다.", "Unsaved settings changes will be lost.")}
              </li>
            )}
            {hasApproval && (
              <li>
                {t("승인을 기다리는 결제 요청이 있습니다.", "A payment request is waiting for your approval.")}
              </li>
            )}
            {checkFailed && (
              <li>
                {t(
                  "대기 중인 결제 요청 상태를 확인하지 못했습니다. 확인 후 종료하십시오.",
                  "Couldn't check pending payment requests. Verify before quitting.",
                )}
              </li>
            )}
          </ul>
        )}
        {error && <p className="mt-3 text-sm text-danger break-words">{error}</p>}
        <div className="mt-5 grid grid-cols-2 gap-2">
          <button type="button" disabled={busy} onClick={onClose} className={secondaryBtn}>
            {t("취소", "Cancel")}
          </button>
          <button
            type="button"
            disabled={disabled || busy || checking}
            onClick={() => void confirmQuit()}
            className={cn(
              "h-10 rounded-[var(--radius-control)] text-md font-semibold transition-colors",
              "bg-danger text-danger-fg hover:not-disabled:bg-danger-hover",
              "disabled:opacity-50 disabled:cursor-not-allowed",
            )}
          >
            {t("종료", "Quit")}
          </button>
        </div>
      </div>
    </motion.div>
  );
}

export function QuitAppRow({
  dirty,
  disabled = false,
  suspended = false,
  variant = "row",
  onOpenChange,
}: {
  dirty: boolean;
  disabled?: boolean;
  suspended?: boolean;
  variant?: "row" | "nav";
  onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const visible = open && !suspended;

  useEffect(() => {
    if (suspended && open) setOpen(false);
  }, [suspended, open]);

  useEffect(() => {
    onOpenChange?.(visible);
  }, [visible, onOpenChange]);

  useEffect(() => () => onOpenChange?.(false), [onOpenChange]);

  return (
    <>
      {variant === "nav" ? (
        <button
          type="button"
          disabled={disabled}
          onClick={() => setOpen(true)}
          className={cn(
            "w-full text-left rounded-[10px] px-3 py-2 inline-flex items-center gap-2 text-md",
            "transition-colors duration-[var(--duration-fast)]",
            "text-danger hover:bg-danger-tint disabled:opacity-50 disabled:pointer-events-none",
          )}
        >
          <LogOut size={15} aria-hidden />
          <span>{t("Kura 종료", "Quit Kura")}</span>
        </button>
      ) : (
        <div className="flex items-center justify-between gap-3 px-4 py-3.5">
          <div className="min-w-0">
            <p className="text-md font-medium text-ink-900">{t("Kura 종료", "Quit Kura")}</p>
            <p className="mt-0.5 text-sm leading-snug text-ink-500">
              {t(
                "백그라운드 상주까지 포함해 앱을 완전히 종료합니다.",
                "Completely exits the app, including background residency.",
              )}
            </p>
          </div>
          <button
            type="button"
            disabled={disabled}
            onClick={() => setOpen(true)}
            className={cn(
              "shrink-0 h-8 px-3.5 rounded-[var(--radius-pill)] text-sm font-medium inline-flex items-center gap-1.5 transition-colors",
              "text-danger bg-danger-tint hover:opacity-90 disabled:opacity-50 disabled:pointer-events-none",
            )}
          >
            <LogOut size={13} aria-hidden />
            {t("Kura 종료", "Quit Kura")}
          </button>
        </div>
      )}

      {typeof document !== "undefined" &&
        createPortal(
          <AnimatePresence>
            {visible && (
              <QuitConfirmDialog
                key="quit-confirm"
                dirty={dirty}
                disabled={disabled}
                onClose={() => setOpen(false)}
              />
            )}
          </AnimatePresence>,
          document.body,
        )}
    </>
  );
}
