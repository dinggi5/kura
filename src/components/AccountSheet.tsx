// 계정 시트 — HD 파생 계정(m/44'/60'/0'/0/n) 전환·추가·이름 변경.
// 승인 대기 중인 요청이 있을 때 계정 전환·추가는 백엔드가 거절한다.

import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Check, Loader2, Pencil, Plus } from "lucide-react";
import { cn } from "@/lib/cn";
import { accountName, shortenAddress } from "@/lib/format";
import type { Account, WalletStatus } from "@/lib/types";
import { inputBase, modalCard, modalOverlay, primaryBtn, secondaryBtn, CloseButton, PwInput } from "@/components/ui";
import { t } from "@/lib/i18n";

export function AccountSheet({
  accounts,
  active,
  onChange,
  onClose,
}: {
  accounts: Account[];
  active: number;
  onChange: (status: WalletStatus) => void;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [pw, setPw] = useState("");
  const [editing, setEditing] = useState<number | null>(null);
  const [draft, setDraft] = useState("");

  async function run(cmd: string, args: Record<string, unknown>, close = false) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const s = await invoke<WalletStatus>(cmd, args);
      onChange(s);
      if (close) onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const switchTo = (index: number) => {
    if (index === active) {
      onClose();
      return;
    }
    void run("switch_account", { index }, true);
  };

  const add = async () => {
    if (!pw) return;
    await run("add_account", { password: pw }, true);
    setPw("");
  };

  const startEdit = (a: Account) => {
    setEditing(a.index);
    setDraft(a.label);
  };
  const saveEdit = () => {
    if (editing === null) return;
    const index = editing;
    setEditing(null);
    void run("rename_account", { index, label: draft });
  };

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      className={modalOverlay}
      onClick={onClose}
    >
      <motion.section
        initial={{ scale: 0.95, opacity: 0, y: 12 }}
        animate={{ scale: 1, opacity: 1, y: 0 }}
        exit={{ scale: 0.97, opacity: 0 }}
        transition={{ type: "spring", stiffness: 340, damping: 26 }}
        className={cn(modalCard, "px-6 py-6")}
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-label={t("계정", "Accounts")}
      >
        <CloseButton onClose={onClose} />
        <p className="text-[11px] tracking-[0.04em] text-[var(--color-ink-500)]">{t("계정", "Accounts")}</p>

        <ul className="mt-4 flex flex-col">
          {accounts.map((a) => {
            const isActive = a.index === active;
            const isEditing = editing === a.index;
            return (
              <li
                key={a.index}
                className={cn(
                  "flex items-center gap-3 -mx-2 px-2 py-2.5 rounded-[10px]",
                  "border-b border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] last:border-b-0",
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
                      if (e.key === "Enter") saveEdit();
                      if (e.key === "Escape") setEditing(null);
                    }}
                    onBlur={saveEdit}
                    className={cn(inputBase, "h-9 text-[13px] flex-1 min-w-0")}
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
                        isActive ? "text-[var(--color-accent)]" : "text-transparent",
                      )}
                      aria-hidden
                    >
                      <Check size={14} />
                    </span>
                    <span className="flex-1 min-w-0">
                      <span
                        className={cn(
                          "block truncate text-[13px] tracking-tight",
                          isActive
                            ? "text-[var(--color-ink-900)] dark:text-[#E8E5DD]"
                            : "text-[var(--color-ink-700)] dark:text-[#B5AFA2]",
                        )}
                      >
                        {accountName(a)}
                      </span>
                      <span className="block text-[11px] font-mono text-[var(--color-ink-300)]" title={a.address}>
                        {shortenAddress(a.address)}
                      </span>
                    </span>
                  </button>
                )}
                {!isEditing && (
                  <button
                    type="button"
                    onClick={() => startEdit(a)}
                    disabled={busy}
                    aria-label={t("이름 바꾸기", "Rename")}
                    className={cn(
                      "shrink-0 w-7 h-7 inline-flex items-center justify-center rounded-full",
                      "text-[var(--color-ink-300)] hover:text-[var(--color-ink-700)]",
                      "hover:bg-[var(--color-ivory-200)] dark:hover:bg-[var(--color-night-700)]",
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
          <div className="mt-4">
            <p className="text-[11px] leading-relaxed text-[var(--color-ink-300)]">
              {t(
                "같은 12단어에서 다음 계정을 만들어요. 백업은 지금 그대로예요 — 그 12단어로 이 계정도 다시 나와요.",
                "Makes the next account from the same 12 words. Your backup stays the same — those words bring this account back too.",
              )}
            </p>
            <div className="mt-3">
              <PwInput
                value={pw}
                onChange={setPw}
                placeholder={t("비밀번호로 계정 추가", "Password to add an account")}
                autoFocus
                onEnter={add}
              />
            </div>
            <div className="mt-3 grid grid-cols-[1fr_1.8fr] gap-2">
              <button
                type="button"
                onClick={() => {
                  setAdding(false);
                  setPw("");
                  setError(null);
                }}
                disabled={busy}
                className={cn(secondaryBtn, "w-full")}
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
              className={cn(secondaryBtn, "mt-4 w-full")}
            >
              <Plus size={13} />
              {t("새 계정", "New account")}
            </button>
            {/* 시드 복구는 계정 0만 복원하므로, 추가 계정은 동일 순서로 다시 생성해야 함을 안내 */}
            {accounts.length === 1 && (
              <p className="mt-3 text-[11px] leading-relaxed text-[var(--color-ink-300)]">
                {t(
                  "전에 쓰던 계정이 더 있다면 다 나올 때까지 「새 계정」을 눌러 주세요 — 같은 주소가 같은 순서로 돌아와요.",
                  "If you had more accounts before, tap 「New account」 until they are all back — the same addresses come back in the same order.",
                )}
              </p>
            )}
          </>
        )}

        {error && <p className="mt-3 text-[12px] text-red-500 font-mono break-all">{error}</p>}
      </motion.section>
    </motion.div>
  );
}
