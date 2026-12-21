import { useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { t } from "@/lib/i18n";
import { modalCard, modalOverlay, primaryBtn, secondaryBtn, useDialogFocus, PwInput } from "../ui";

export function SealPassword({ title, onCancel, onConfirm, busy = false }: {
  title: string;
  onCancel: () => void;
  onConfirm: (password: string) => void;
  busy?: boolean;
}) {
  const [password, setPassword] = useState("");
  const sent = useRef(false);
  const ref = useDialogFocus(() => { if (!busy) onCancel(); });
  function confirm() {
    if (!password || busy || sent.current) return;
    sent.current = true;
    setPassword("");
    onConfirm(password);
  }
  return (
    <div className={modalOverlay}>
      <section ref={ref} role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}
        className={cn(modalCard, "space-y-4 p-6 outline-none")}>
        <h2 className="text-lg font-semibold break-words [overflow-wrap:anywhere]">{title}</h2>
        <p className="text-md text-ink-700">{t("지갑 비밀번호를 다시 입력하십시오.", "Re-enter your wallet password.")}</p>
        <fieldset disabled={busy}>
          <PwInput autoFocus value={password} onChange={setPassword} onEnter={confirm}
            placeholder={t("비밀번호", "Password")} />
        </fieldset>
        <div className="grid grid-cols-2 gap-2">
          <button type="button" className={cn(secondaryBtn, "h-11")} disabled={busy} onClick={onCancel}>
            {t("취소", "Cancel")}
          </button>
          <button type="button" className={primaryBtn} disabled={busy || !password} onClick={confirm}>
            {busy ? t("확인 중…", "Checking…") : t("확인", "Confirm")}
          </button>
        </div>
      </section>
    </div>
  );
}
