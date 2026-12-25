// 토큰 추가 시트 — 기본 토큰(ETH·USDC) · Base 메인넷 검증 스테이블코인(USDT·EURC·DAI) · 추가 토큰 관리 + ERC-20 계약 주소 직접 입력.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Check, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { notifySync } from "@/lib/sync";
import {
  DEFAULT_TOKENS,
  MAINNET_STABLE_PRESETS,
  MAX_TOKENS,
  type TokenPreset,
} from "@/lib/tokens";
import type { TokenBalance } from "@/lib/types";
import { RemoveTokenDialog } from "@/components/RemoveTokenDialog";
import { TokenIcon } from "@/components/TokenIcon";
import {
  CloseButton,
  inputBase,
  modalCard,
  modalOverlay,
  primaryBtn,
  secondaryBtn,
  useDialogFocus,
} from "@/components/ui";

export function AddTokenSheet({
  tokens,
  onChanged,
  onSealBlocked,
  onClose,
}: {
  tokens: TokenBalance[];
  onChanged: () => Promise<void> | void;
  onSealBlocked: () => void;
  onClose: () => void;
}) {
  const chain = useChain();
  const [draft, setDraft] = useState("");
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState<{ address: string; symbol: string } | null>(null);
  const busyRef = useRef(false);
  const openedChainRef = useRef(chain.id);

  const dialogRef = useDialogFocus(() => {
    if (!busyRef.current) onClose();
  });

  // 시트가 열린 사이 다른 창에서 체인이 바뀌면 입력·오류·제거 확인 상태를 초기화한다.
  useEffect(() => {
    if (openedChainRef.current !== chain.id) {
      openedChainRef.current = chain.id;
      setDraft("");
      setError(null);
      setConfirmRemove(null);
    }
  }, [chain.id]);

  const existingAddrs = new Set(tokens.map((tok) => tok.address.toLowerCase()));
  const presetAddrs = new Set(chain.testnet ? [] : MAINNET_STABLE_PRESETS.map((p) => p.address.toLowerCase()));
  const extraCustomTokens = tokens.filter((tok) => !presetAddrs.has(tok.address.toLowerCase()));
  const atLimit = tokens.length >= MAX_TOKENS;

  async function addToken(address: string, key: string, clearForm = false) {
    if (busyRef.current || !address.trim()) return;
    const reqChain = chain.id;
    busyRef.current = true;
    setBusyKey(key);
    setError(null);
    try {
      await invoke("add_token", {
        address: address.trim(),
        expectedChainId: reqChain,
      });
      if (clearForm) setDraft("");
      notifySync();
      await onChanged();
    } catch (e) {
      if (isSealBlocked(e)) {
        onSealBlocked();
        onClose();
        return;
      }
      if (openedChainRef.current === reqChain) setError(String(e));
    } finally {
      busyRef.current = false;
      setBusyKey(null);
    }
  }

  async function removeToken(address: string) {
    if (busyRef.current) return;
    const reqChain = chain.id;
    busyRef.current = true;
    setBusyKey(`rm:${address.toLowerCase()}`);
    setError(null);
    setConfirmRemove(null);
    try {
      await invoke("remove_token", {
        address,
        expectedChainId: reqChain,
      });
      notifySync();
      await onChanged();
    } catch (e) {
      if (isSealBlocked(e)) {
        onSealBlocked();
        onClose();
        return;
      }
      if (openedChainRef.current === reqChain) setError(String(e));
    } finally {
      busyRef.current = false;
      setBusyKey(null);
    }
  }

  function addPreset(p: TokenPreset) {
    void addToken(p.address, p.address.toLowerCase());
  }

  function onCustomSubmit(e: React.FormEvent) {
    e.preventDefault();
    void addToken(draft, "custom", true);
  }

  const addPillCls = cn(
    "shrink-0 inline-flex items-center justify-center gap-1 h-8 px-3.5 rounded-[var(--radius-pill)]",
    "text-sm font-semibold transition-opacity duration-[var(--duration-fast)]",
    "bg-ink-900 text-bg hover:not-disabled:opacity-90",
    "disabled:opacity-40 disabled:cursor-not-allowed",
  );

  return (
    <motion.div
      className={modalOverlay}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={(e) => {
        if (e.target === e.currentTarget && !busyRef.current && !confirmRemove) onClose();
      }}
    >
      <section
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t("토큰 추가", "Add token")}
        inert={confirmRemove ? true : undefined}
        className={cn(modalCard, "w-full max-w-[440px] max-h-[85vh] overflow-y-auto px-6 py-6 outline-none")}
      >
        <div className="flex items-start justify-between gap-3 pr-7">
          <div>
            <h2 className="text-lg font-semibold leading-tight text-ink-900">{t("토큰 추가", "Add token")}</h2>
            <p className="mt-1 text-sm text-ink-500">
              {t(`${chain.name}에서 잔액을 볼 토큰을 관리합니다.`, `Manage tokens tracked on ${chain.name}.`)}
            </p>
          </div>
          <CloseButton onClose={() => !busyRef.current && onClose()} />
        </div>

        {/* 기본 토큰(ETH·USDC) + Base 메인넷 공식 프리셋(USDT·EURC·DAI) + 직접 추가한 ERC-20 */}
        <div className="mt-5 flex flex-col gap-1">
          {DEFAULT_TOKENS.map((tok) => (
            <div key={tok.symbol} className="flex items-center justify-between gap-3 py-2">
              <div className="min-w-0 flex items-center gap-2.5">
                <TokenIcon symbol={tok.symbol} official />
                <div className="min-w-0">
                  <span className="block text-md font-semibold leading-tight text-ink-900">{tok.symbol}</span>
                  <span className="block text-sm text-ink-500">{tok.name}</span>
                </div>
              </div>
              <span className="shrink-0 inline-flex items-center gap-1 text-sm font-semibold text-ok">
                <Check size={13} aria-hidden />
                {t("추가 완료", "Added")}
              </span>
            </div>
          ))}

          {!chain.testnet &&
            MAINNET_STABLE_PRESETS.map((p) => {
              const lower = p.address.toLowerCase();
              const added = existingAddrs.has(lower);
              const adding = busyKey === lower;
              const removing = busyKey === `rm:${lower}`;
              return (
                <div key={p.address} className="flex items-center justify-between gap-3 py-2">
                  <div className="min-w-0 flex items-center gap-2.5">
                    <TokenIcon symbol={p.symbol} official />
                    <div className="min-w-0">
                      <span className="block text-md font-semibold leading-tight text-ink-900">{p.symbol}</span>
                      <span className="block font-mono text-sm text-ink-500" title={p.address}>
                        {shortenAddress(p.address)}
                      </span>
                    </div>
                  </div>
                  {added ? (
                    <div className="shrink-0 flex items-center gap-3">
                      <span className="inline-flex items-center gap-1 text-sm font-semibold text-ok">
                        <Check size={13} aria-hidden />
                        {t("추가 완료", "Added")}
                      </span>
                      <button
                        type="button"
                        disabled={busyKey !== null}
                        onClick={() => setConfirmRemove({ address: p.address, symbol: p.symbol })}
                        className="text-sm font-semibold text-danger hover:underline underline-offset-2 disabled:opacity-40"
                      >
                        {removing ? <Loader2 size={13} className="animate-spin" /> : t("제거", "Remove")}
                      </button>
                    </div>
                  ) : (
                    <button
                      type="button"
                      disabled={busyKey !== null || atLimit}
                      onClick={() => addPreset(p)}
                      className={addPillCls}
                    >
                      {adding ? <Loader2 size={13} className="animate-spin" /> : t("추가", "Add")}
                    </button>
                  )}
                </div>
              );
            })}

          {extraCustomTokens.map((tok) => {
            const removing = busyKey === `rm:${tok.address.toLowerCase()}`;
            return (
              <div key={tok.address} className="flex items-center justify-between gap-3 py-2">
                <div className="min-w-0 flex items-center gap-2.5">
                  <TokenIcon symbol={tok.symbol} />
                  <div className="min-w-0">
                    <span className="block text-md font-semibold leading-tight truncate text-ink-900">
                      {tok.symbol}
                    </span>
                    <span className="block font-mono text-sm text-ink-500" title={tok.address}>
                      {shortenAddress(tok.address)}
                    </span>
                  </div>
                </div>
                <div className="shrink-0 flex items-center gap-3">
                  <span className="inline-flex items-center gap-1 text-sm font-semibold text-ok">
                    <Check size={13} aria-hidden />
                    {t("추가 완료", "Added")}
                  </span>
                  <button
                    type="button"
                    disabled={busyKey !== null}
                    onClick={() => setConfirmRemove({ address: tok.address, symbol: tok.symbol })}
                    className="text-sm font-semibold text-danger hover:underline underline-offset-2 disabled:opacity-40"
                  >
                    {removing ? <Loader2 size={13} className="animate-spin" /> : t("제거", "Remove")}
                  </button>
                </div>
              </div>
            );
          })}
        </div>

        {/* 임의 ERC-20 계약 주소 직접 입력 (온체인 symbol·decimals 확인) */}
        <form onSubmit={onCustomSubmit} className="mt-6 flex flex-col gap-3">
          <div>
            <label className="block text-sm font-semibold text-ink-700" htmlFor="kura-token-addr">
              {t("ERC-20 계약 주소 직접 입력", "Add by ERC-20 contract address")}
            </label>
            <p className="mt-0.5 text-sm text-ink-500">
              {chain.testnet
                ? t(
                    "테스트넷에서는 계약 주소를 직접 입력하면 기호와 소수 자릿수를 온체인으로 확인해 추가합니다.",
                    "On testnet, paste a contract address to verify its symbol and decimals on-chain.",
                  )
                : t(
                    "계약에서 기호와 소수 자릿수를 온체인으로 확인해 추가합니다.",
                    "Verifies symbol and decimals on-chain before adding.",
                  )}
            </p>
          </div>
          <input
            id="kura-token-addr"
            type="text"
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              if (error) setError(null);
            }}
            placeholder={t("토큰 계약 주소 0x…", "Token contract address 0x…")}
            disabled={busyKey !== null || atLimit}
            spellCheck={false}
            autoComplete="off"
            className={cn(inputBase, "h-10 font-mono text-sm")}
          />

          {atLimit && (
            <p className="text-sm text-ink-500">
              {t(`토큰은 최대 ${MAX_TOKENS}개까지 추가할 수 있습니다.`, `You can add up to ${MAX_TOKENS} tokens.`)}
            </p>
          )}
          {error && <p role="alert" className="text-sm text-danger leading-relaxed break-words">{error}</p>}

          <div className="mt-1 grid grid-cols-2 gap-2">
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={onClose}
              className={secondaryBtn}
            >
              {t("닫기", "Close")}
            </button>
            <button
              type="submit"
              disabled={busyKey !== null || atLimit || !draft.trim()}
              className={primaryBtn}
            >
              {busyKey === "custom" ? (
                <span className="inline-flex items-center justify-center gap-1.5">
                  <Loader2 size={14} className="animate-spin" />
                  {t("확인 중", "Checking")}
                </span>
              ) : (
                t("추가", "Add")
              )}
            </button>
          </div>
        </form>
      </section>

      {confirmRemove && (
        <RemoveTokenDialog
          symbol={confirmRemove.symbol}
          busy={busyKey !== null}
          onCancel={() => setConfirmRemove(null)}
          onConfirm={() => void removeToken(confirmRemove.address)}
        />
      )}
    </motion.div>
  );
}
