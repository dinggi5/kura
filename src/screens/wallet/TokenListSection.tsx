// 큰 창 홈 하단 접기/펼치기 토큰 목록 — ETH · USDC 기본 상시 표시 + 추가 ERC-20 토큰 잔액·제거.
// 검증된 기본/공식 계약은 원형 브랜드 심볼로, 임의 사용자 계약은 모노그램과 축약 주소로 구분해 심볼 사칭을 막는다.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronDown, ChevronRight, Plus, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { fmtAmount, shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSealBlocked } from "@/lib/seal";
import { notifySync } from "@/lib/sync";
import { fmtTokenAmount, isOfficialPresetToken } from "@/lib/tokens";
import type { TokenBalance } from "@/lib/types";
import { RemoveTokenDialog } from "@/components/RemoveTokenDialog";
import { TokenIcon } from "@/components/TokenIcon";
import { usePref } from "@/components/win";

export function TokenListSection({
  eth,
  usdc,
  usdcFiat,
  tokens,
  disabled,
  addDisabled,
  onAdd,
  onChanged,
}: {
  eth: string | undefined;
  usdc: string | undefined;
  usdcFiat: string | null;
  tokens: TokenBalance[];
  disabled: boolean;
  addDisabled: boolean;
  onAdd: () => void;
  onChanged: () => Promise<void> | void;
}) {
  const chain = useChain();
  const [openPref, setOpenPref] = usePref<"0" | "1">("tokensOpen", "0");
  const open = openPref === "1";
  const [confirmRemove, setConfirmRemove] = useState<{
    tok: TokenBalance;
    chainId: number;
  } | null>(null);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
  }, [chain.id]);

  // 제거 확인창이 열린 사이 체인이 바뀌면 즉시 닫아 다른 체인의 토큰이 지워지지 않게 한다.
  useEffect(() => {
    if (confirmRemove && confirmRemove.chainId !== chain.id) {
      setConfirmRemove(null);
    }
  }, [chain.id, confirmRemove]);

  async function removeConfirmed(address: string, expectedChainId: number) {
    if (removing) return;
    setRemoving(true);
    setError(null);
    setConfirmRemove(null);
    try {
      await invoke("remove_token", { address, expectedChainId });
      notifySync();
      await onChanged();
    } catch (e) {
      if (isSealBlocked(e)) void onChanged();
      else setError(String(e));
    } finally {
      setRemoving(false);
    }
  }

  return (
    <div className="mt-7 pt-1">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          onClick={() => setOpenPref(open ? "0" : "1")}
          aria-expanded={open}
          className="inline-flex items-center gap-1.5 text-md font-semibold text-ink-700 hover:text-ink-900 transition-colors"
        >
          {open ? <ChevronDown size={15} aria-hidden /> : <ChevronRight size={15} aria-hidden />}
          <span>{t("토큰 목록", "Tokens")}</span>
        </button>
        <button
          type="button"
          onClick={onAdd}
          disabled={addDisabled}
          className={cn(
            "shrink-0 inline-flex items-center gap-1 h-7 px-2.5 rounded-[var(--radius-pill)]",
            "text-sm font-medium text-ink-500 hover:text-ink-900 hover:bg-surface transition-colors",
            "disabled:opacity-40 disabled:cursor-not-allowed",
          )}
        >
          <Plus size={13} aria-hidden />
          {t("토큰 추가", "Add token")}
        </button>
      </div>

      {open && (
        <div className="mt-3 flex flex-col gap-1">
          {/* 기본 토큰(ETH · USDC)은 잔액이 0이어도 항상 표시한다. */}
          <TokenRow symbol="ETH" official amount={fmtAmount(eth, 5)} />
          <TokenRow symbol="USDC" official amount={fmtAmount(usdc, 2, 2)} fiat={usdcFiat} />
          {tokens.map((tok) => {
            const official = isOfficialPresetToken(chain.id, tok.address, tok.symbol);
            return (
              <TokenRow
                key={tok.address}
                symbol={tok.symbol}
                official={official}
                addrHint={!official ? shortenAddress(tok.address) : undefined}
                addrTitle={tok.address}
                amount={fmtTokenAmount(tok.balance)}
                removeDisabled={disabled || removing}
                onRemove={() => setConfirmRemove({ tok, chainId: chain.id })}
              />
            );
          })}
        </div>
      )}

      {error && <p role="alert" className="mt-2 text-sm text-danger break-words">{error}</p>}

      {confirmRemove && (
        <RemoveTokenDialog
          symbol={confirmRemove.tok.symbol}
          busy={removing}
          onCancel={() => setConfirmRemove(null)}
          onConfirm={() => void removeConfirmed(confirmRemove.tok.address, confirmRemove.chainId)}
        />
      )}
    </div>
  );
}

function TokenRow({
  symbol,
  official = false,
  addrHint,
  addrTitle,
  amount,
  fiat,
  removeDisabled,
  onRemove,
}: {
  symbol: string;
  official?: boolean;
  addrHint?: string;
  addrTitle?: string;
  amount: string;
  fiat?: string | null;
  removeDisabled?: boolean;
  onRemove?: () => void;
}) {
  return (
    <div className="group flex items-center justify-between gap-3 py-2 min-w-0">
      <div className="min-w-0 flex items-center gap-2.5" title={addrTitle}>
        <TokenIcon symbol={symbol} official={official} />
        <span className="text-md font-semibold text-ink-900 truncate">{symbol}</span>
        {addrHint && <span className="font-mono text-sm text-ink-500 shrink-0">{addrHint}</span>}
      </div>
      <div className="shrink-0 flex items-center gap-2">
        {fiat && <span className="text-sm text-ink-500 num">≈ {fiat}</span>}
        <span className="num text-md text-ink-900">{amount}</span>
        {onRemove && (
          <button
            type="button"
            disabled={removeDisabled}
            onClick={onRemove}
            title={t("목록에서 제거", "Remove from list")}
            aria-label={t(`${symbol} 목록에서 제거`, `Remove ${symbol}`)}
            className={cn(
              "w-6 h-6 grid place-items-center rounded-full text-ink-300",
              "opacity-0 group-hover:opacity-100 focus-visible:opacity-100",
              "hover:text-danger hover:bg-surface transition-colors",
              "disabled:opacity-0 disabled:group-hover:opacity-0 disabled:pointer-events-none",
            )}
          >
            <X size={13} />
          </button>
        )}
      </div>
    </div>
  );
}
