// 계정 시트 — HD 파생 계정(m/44'/60'/0'/0/n) 전환·추가·이름 변경.
// 승인 대기 중인 요청이 있을 때 계정 전환·추가는 백엔드가 거절한다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Check, Loader2, Pencil, Plus } from "lucide-react";
import { cn } from "@/lib/cn";
import { accountName, shortenAddress } from "@/lib/format";
import type { Account, WalletStatus } from "@/lib/types";
import {
  inputBase,
  modalCard,
  modalOverlay,
  primaryBtn,
  secondaryBtn,
  useDialogFocus,
  CloseButton,
  PwInput,
} from "@/components/ui";
import { t } from "@/lib/i18n";

export function AccountSheet({
  accounts,
  accountsVerified,
  active,
  onChange,
  onClose,
}: {
  accounts: Account[];
  accountsVerified: boolean;
  active: number;
  onChange: (status: WalletStatus) => void;
  onClose: () => void;
}) {
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [pw, setPw] = useState("");
  const [editing, setEditing] = useState<number | null>(null);
  const editingRef = useRef<number | null>(null);
  const editDoneRef = useRef(false);
  const renameBtnRefs = useRef<Record<number, HTMLButtonElement | null>>({});
  const [draft, setDraft] = useState("");
  useEffect(() => {
    editingRef.current = editing;
  }, [editing]);
  const requestClose = () => {
    if (!busyRef.current) onClose();
  };
  const dialogRef = useDialogFocus(() => {
    if (busyRef.current || editingRef.current !== null) return;
    onClose();
  });

  async function run(cmd: string, args: Record<string, unknown>, close = false) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const s = await invoke<WalletStatus>(cmd, args);
      onChange(s);
      if (close) onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  const switchTo = (index: number) => {
    if (busyRef.current) return;
    if (index === active) {
      onClose();
      return;
    }
    void run("switch_account", { index }, true);
  };

  const add = async () => {
    if (!pw || busyRef.current) return;
    const password = pw;
    setPw("");
    await run("add_account", { password }, true);
  };

  const restoreEditFocus = (index: number) => {
    requestAnimationFrame(() => {
      const btn = renameBtnRefs.current[index];
      if (btn?.isConnected && !btn.disabled) btn.focus();
      else dialogRef.current?.focus();
    });
  };

  const startEdit = (a: Account) => {
    if (busyRef.current) return;
    editDoneRef.current = false;
    editingRef.current = a.index;
    setEditing(a.index);
    setDraft(a.label);
  };
  const cancelEdit = (index: number) => {
    if (editDoneRef.current) return;
    editDoneRef.current = true;
    setEditing(null);
    restoreEditFocus(index);
  };
  const saveEdit = (index: number) => {
    if (editDoneRef.current || editing !== index) return;
    editDoneRef.current = true;
    const label = draft;
    const prev = accounts.find((a) => a.index === index)?.label ?? "";
    setEditing(null);
    restoreEditFocus(index);
    if (label.trim() === prev.trim()) return;
    void run("rename_account", { index, label });
  };

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      className={modalOverlay}
      onClick={requestClose}
    >
      <motion.section
        ref={dialogRef}
        tabIndex={-1}
        initial={{ scale: 0.96, opacity: 0, y: 10 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ duration: 0.2, ease: [0.25, 0.1, 0.3, 1] }}
        className={cn(modalCard, "px-6 py-6 outline-none")}
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={t("계정", "Accounts")}
      >
        <CloseButton onClose={requestClose} disabled={busy} />
        <p className="text-sm font-medium text-ink-500">{t("계정", "Accounts")}</p>

        <ul className="mt-4 flex flex-col gap-1">
          {accounts.map((a) => {
            const isActive = a.index === active;
            const isEditing = editing === a.index;
            return (
              <li
                key={a.index}
                className={cn(
                  "flex items-center gap-3 -mx-2 px-2.5 py-2.5 rounded-[var(--radius-control)] transition-colors",
                  isActive ? "bg-surface" : "hover:bg-surface",
                )}
              >
                {isEditing ? (
                  <input
                    autoFocus
                    value={draft}
                    maxLength={24}
                    placeholder={t(`계정 ${a.index + 1}`, `Account ${a.index + 1}`)}
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        saveEdit(a.index);
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        cancelEdit(a.index);
                      }
                    }}
                    onBlur={() => saveEdit(a.index)}
                    className={cn(inputBase, "h-9 text-md flex-1 min-w-0")}
                  />
                ) : (
                  <button
                    type="button"
                    onClick={() => switchTo(a.index)}
                    disabled={busy}
                    className="flex-1 min-w-0 flex items-center gap-3 text-left disabled:opacity-50"
                  >
                    <span
                      className={cn(
                        "shrink-0 w-4 flex justify-center",
                        isActive ? "text-ok" : "text-transparent",
                      )}
                      aria-hidden
                    >
                      <Check size={14} />
                    </span>
                    <span className="flex-1 min-w-0">
                      <span
                        className={cn(
                          "block truncate text-md tracking-tight",
                          isActive ? "font-medium text-ink-900" : "text-ink-700",
                        )}
                      >
                        {accountName(a)}
                      </span>
                      {!accountsVerified ? (
                        <span className="block text-sm text-ink-500">{t("주소 확인 필요", "Address not verified")}</span>
                      ) : (
                        <span className="block text-sm font-mono text-ink-500" title={a.address}>
                          {shortenAddress(a.address)}
                        </span>
                      )}
                    </span>
                  </button>
                )}
                {!isEditing && (
                  <button
                    ref={(el) => {
                      renameBtnRefs.current[a.index] = el;
                    }}
                    type="button"
                    onClick={() => startEdit(a)}
                    disabled={busy}
                    aria-label={t("이름 바꾸기", "Rename")}
                    className={cn(
                      "shrink-0 w-7 h-7 inline-flex items-center justify-center rounded-full",
                      "text-ink-500 hover:text-ink-900 hover:bg-surface-hover",
                      "transition-colors duration-[var(--duration-base)] disabled:opacity-40",
                    )}
                  >
                    <Pencil size={12} />
                  </button>
                )}
              </li>
            );
          })}
        </ul>

        {adding ? (
          <div className="mt-5">
            <p className="text-sm leading-relaxed text-ink-500">
              {t(
                "같은 복구 문구에서 다음 계정을 만듭니다. 백업은 그대로이며, 그 복구 문구로 이 계정도 다시 나옵니다.",
                "Makes the next account from the same recovery phrase. Your backup stays the same, and that phrase brings this account back too.",
              )}
            </p>
            <div className="mt-3">
              <PwInput
                value={pw}
                onChange={setPw}
                placeholder={t("비밀번호로 계정 추가", "Password to add an account")}
                autoFocus
                disabled={busy}
                onEnter={add}
              />
            </div>
            <div className="mt-3 grid grid-cols-[1fr_1.8fr] gap-2.5">
              <button
                type="button"
                onClick={() => {
                  setAdding(false);
                  setPw("");
                  setError(null);
                }}
                disabled={busy}
                className={cn(secondaryBtn, "w-full h-11")}
              >
                {t("취소", "Cancel")}
              </button>
              <button type="button" onClick={add} disabled={!pw || busy} className={primaryBtn}>
                {busy ? <Loader2 size={15} className="animate-spin" /> : <Plus size={15} />}
                {t("계정 추가", "Add account")}
              </button>
            </div>
          </div>
        ) : (
          <>
            <button
              type="button"
              onClick={() => {
                setAdding(true);
                setError(null);
              }}
              disabled={busy}
              className={cn(secondaryBtn, "mt-5 w-full")}
            >
              <Plus size={14} />
              {t("새 계정", "New account")}
            </button>
            {/* 시드 복구는 계정 0만 복원하므로, 추가 계정은 동일 순서로 다시 생성해야 함을 안내 */}
            {accounts.length === 1 && (
              <p className="mt-3 text-sm leading-relaxed text-ink-500">
                {t(
                  "전에 쓰던 계정이 더 있다면 모두 나올 때까지 «새 계정»을 누르십시오. 같은 주소가 같은 순서로 돌아옵니다.",
                  "If you had more accounts before, click «New account» until they are all back. The same addresses come back in the same order.",
                )}
              </p>
            )}
          </>
        )}

        {error && <p className="mt-3 text-sm text-danger font-mono break-all">{error}</p>}
      </motion.section>
    </motion.div>
  );
}
