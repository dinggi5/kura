// 잔액 카드 — 메인 화면의 첫 면. 홈 잔액(text-hero) + 보조 통화 + 가스 한 줄 + 더한 토큰 + 주소 복사.

import { Check, Copy, Fuel, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { fmtFiat, useFiatRate } from "@/lib/fiat";
import { fmtAmount, shortenAddress } from "@/lib/format";
import type { Balances, TokenBalance } from "@/lib/types";
import { cardBase } from "@/components/ui";
import { TokenList } from "@/components/TokenList";
import { t } from "@/lib/i18n";

export function BalanceCard({
  address,
  copied,
  onCopy,
  onVerify,
  balances,
  chainId,
  balanceError,
  refreshing,
  sending = false,
  onRefresh,
  onRequestRemoveToken,
  vaultSlot,
}: {
  address: string | null;
  copied: boolean;
  onCopy: () => void;
  onVerify?: () => void;
  balances: Balances | null;
  chainId: number | undefined;
  balanceError: string | null;
  refreshing: boolean;
  sending?: boolean;
  onRefresh: () => void;
  onRequestRemoveToken: (tok: TokenBalance) => void;
  vaultSlot?: React.ReactNode;
}) {
  const formatted = balanceError ? "—" : fmtAmount(balances?.usdc, 2, 2);
  const rate = useFiatRate(balances?.usdc, chainId);
  const fiat = fmtFiat(balanceError ? undefined : balances?.usdc, rate);
  const amountSize =
    formatted.length > 12
      ? "text-lg break-all"
      : formatted.length > 9
        ? "text-lg min-[640px]:text-hero break-all"
        : "text-hero";

  return (
    <section className={cn(cardBase, "px-7 py-8 win:px-8 win:py-10")}>
      <div className="flex items-center justify-between">
        <span aria-hidden />
        <button
          type="button"
          onClick={onRefresh}
          disabled={refreshing || !address}
          aria-label={t("잔액 새로고침", "Refresh balance")}
          className={cn(
            "inline-flex items-center justify-center w-8 h-8 rounded-full",
            "text-ink-500 bg-bg hover:text-ink-900 hover:bg-surface-hover",
            "transition-colors duration-[var(--duration-base)]",
            "disabled:opacity-40 disabled:cursor-not-allowed",
          )}
        >
          <RefreshCw size={14} className={refreshing ? "animate-spin" : ""} />
        </button>
      </div>

      <div className="mt-5 flex flex-wrap items-baseline gap-x-2.5 gap-y-1 min-w-0">
        <span className={cn("balance leading-none num text-ink-900", amountSize)}>{formatted}</span>
        <span className="shrink-0 text-md font-medium text-ink-500 tracking-tight">USDC</span>
      </div>
      {fiat && <p className="mt-2 text-md text-ink-500 num">≈ {fiat}</p>}

      <p className="mt-3 flex items-center gap-1.5 text-sm text-ink-500 num">
        <Fuel size={13} className="text-ink-300" />
        {balanceError ? (
          <span className="text-danger text-sm">{t("잔액 조회 실패", "Couldn't load balance")}</span>
        ) : (
          <>
            {t("가스용 ETH ", "ETH for gas ")}
            {fmtAmount(balances?.eth, 5)}
          </>
        )}
      </p>

      {vaultSlot}

      {address && balances && !balanceError && (
        <TokenList
          tokens={balances.tokens}
          disabled={refreshing || sending}
          onChanged={onRefresh}
          onRequestRemove={onRequestRemoveToken}
        />
      )}

      {address ? <div className="mt-8">
        <button
          type="button"
          onClick={onCopy}
          className={cn(
            "group inline-flex items-center gap-2",
            "text-sm text-ink-700 font-mono tracking-tight",
            "transition-colors duration-[var(--duration-base)]",
            "hover:text-ink-900",
          )}
          title={address}
        >
          <span>{shortenAddress(address)}</span>
          {copied ? (
            <Check size={13} className="text-ok" />
          ) : (
            <Copy size={13} className="text-ink-300 group-hover:text-ink-700 transition-colors" />
          )}
        </button>
      </div> : (
        <div className="mt-8 flex flex-wrap items-center justify-between gap-2 text-sm text-ink-700">
          <p>{t("받기에서 지갑 주소를 먼저 확인하십시오.", "Verify your wallet address in Receive first.")}</p>
          {onVerify && (
            <button type="button" onClick={onVerify} className="font-medium text-ink-900 underline">
              {t("주소 확인", "Verify")}
            </button>
          )}
        </div>
      )}
    </section>
  );
}
