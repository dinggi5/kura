// 홈에 더한 ERC-20 토큰 — 잔액을 보여 주고, 계약 주소로 추가 · 삭제한다. 수동 보내기에서 고를 수 있고 AI 결제에는 쓰이지 않는다.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { notifySync } from "@/lib/sync";
import { fmtTokenAmount, MAX_TOKENS } from "@/lib/tokens";
import type { TokenBalance } from "@/lib/types";
import { inputBase } from "@/components/ui";

export function TokenList({
  tokens,
  disabled,
  onChanged,
  onRequestRemove,
}: {
  tokens: TokenBalance[];
  disabled: boolean;
  onChanged: () => void;
  onRequestRemove: (tok: TokenBalance) => void;
}) {
  const chain = useChain();
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState("");
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const chainRef = useRef(chain.id);

  useEffect(() => {
    if (chainRef.current !== chain.id) {
      chainRef.current = chain.id;
      setDraft("");
      setError(null);
      setAdding(false);
    }
  }, [chain.id]);

  const done = () => {
    onChanged();
    notifySync();
  };

  // 봉인 차단은 잔액을 다시 읽으면 확인 흐름이 열리므로 문구 대신 그쪽으로 넘긴다.
  const fail = (e: unknown, reqChain: number) => {
    if (isSealBlocked(e)) onChanged();
    else if (chainRef.current === reqChain) setError(String(e));
  };

  const close = () => {
    setAdding(false);
    setDraft("");
    setError(null);
  };

  const add = async () => {
    if (busyRef.current || !draft.trim()) return;
    const reqChain = chain.id;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await invoke("add_token", { address: draft.trim(), expectedChainId: reqChain });
      if (chainRef.current === reqChain) {
        setDraft("");
        setAdding(false);
      }
      done();
    } catch (e) {
      fail(e, reqChain);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  return (
    <div className="mt-6">
      {tokens.length > 0 && (
        <ul className="space-y-2.5">
          {tokens.map((tok) => (
            <li key={tok.address} className="group flex items-center gap-3 min-w-0 text-sm">
              <span className="font-medium text-ink-700 tracking-tight" title={tok.address}>
                {tok.symbol}
              </span>
              <span className="text-ink-500 font-mono tracking-tight">
                {shortenAddress(tok.address)}
              </span>
              <span className="ml-auto num text-ink-700 truncate">
                {fmtTokenAmount(tok.balance)}
              </span>
              <button
                type="button"
                onClick={() => onRequestRemove(tok)}
                disabled={disabled || busy}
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
              if (e.key === "Escape") close();
            }}
            onBlur={() => {
              if (!draft.trim() && !busy) close();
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
          disabled={disabled || tokens.length >= MAX_TOKENS}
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
