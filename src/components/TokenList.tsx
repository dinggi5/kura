// 홈에 더한 ERC-20 토큰 — 잔액만 보여 주고, 계약 주소로 추가 · 삭제한다. 결제 · 보내기는 USDC 그대로다.

import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { fmtAmount, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { notifySync } from "@/lib/sync";
import type { TokenBalance } from "@/lib/types";
import { inputBase } from "@/components/ui";

export function TokenList({
  tokens,
  disabled,
  onChanged,
}: {
  tokens: TokenBalance[];
  disabled: boolean;
  onChanged: () => void;
}) {
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const done = () => {
    onChanged();
    notifySync();
  };

  const add = async () => {
    if (busy || !draft.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await invoke("add_token", { address: draft.trim() });
      setDraft("");
      setAdding(false);
      done();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (address: string) => {
    setError(null);
    try {
      await invoke("remove_token", { address });
      done();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="mt-6">
      {tokens.length > 0 && (
        <ul className="space-y-2.5">
          {tokens.map((tok) => (
            <li key={tok.address} className="group flex items-center gap-3 min-w-0 text-md">
              <span className="font-medium text-ink-900 tracking-tight" title={tok.address}>
                {tok.symbol}
              </span>
              <span className="text-sm text-ink-300 font-mono tracking-tight">
                {shortenAddress(tok.address)}
              </span>
              <span className="ml-auto num text-ink-900 truncate">
                {tok.balance == null ? "—" : fmtAmount(tok.balance, 4)}
              </span>
              <button
                type="button"
                onClick={() => void remove(tok.address)}
                disabled={disabled}
                aria-label={t(`${tok.symbol} 빼기`, `Remove ${tok.symbol}`)}
                className={cn(
                  "shrink-0 -mr-1 p-1 rounded-full text-ink-300",
                  "opacity-0 group-hover:opacity-100 focus-visible:opacity-100",
                  "hover:text-ink-900 transition-opacity duration-[var(--duration-base)]",
                  "disabled:hidden",
                )}
              >
                <X size={13} />
              </button>
            </li>
          ))}
        </ul>
      )}

      {adding ? (
        <form
          className={cn("flex gap-2", tokens.length > 0 && "mt-4")}
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <input
            autoFocus
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setAdding(false);
                setError(null);
              }
            }}
            placeholder={t("토큰 계약 주소 0x…", "Token contract address 0x…")}
            aria-label={t("토큰 계약 주소", "Token contract address")}
            spellCheck={false}
            autoComplete="off"
            className={cn(inputBase, "h-10 text-sm font-mono")}
          />
          <button
            type="submit"
            disabled={busy || !draft.trim()}
            className={cn(
              "shrink-0 h-10 px-4 rounded-[var(--radius-control)]",
              "text-sm font-medium bg-ok text-ok-fg",
              "transition-colors duration-[var(--duration-base)] hover:not-disabled:bg-ok-hover",
              "disabled:opacity-40 disabled:cursor-not-allowed",
            )}
          >
            {busy ? t("확인 중", "Checking") : t("추가", "Add")}
          </button>
        </form>
      ) : (
        <button
          type="button"
          onClick={() => setAdding(true)}
          disabled={disabled || tokens.length >= 20}
          className={cn(
            "inline-flex items-center gap-1.5 text-sm text-ink-500",
            "hover:text-ink-900 transition-colors duration-[var(--duration-base)]",
            "disabled:opacity-40 disabled:cursor-not-allowed",
            tokens.length > 0 && "mt-4",
          )}
        >
          <Plus size={13} />
          {t("토큰 추가", "Add token")}
        </button>
      )}
      {error && <p className="mt-2 text-sm text-danger">{error}</p>}
    </div>
  );
}
