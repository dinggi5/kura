// 보낼 자산 선택 — 등록 토큰이 없으면 USDC · ETH 두 칸만 보인다.

import { useChain } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { BUILTIN_ASSETS, tokenAsset, tokenRemoved, type SendAsset } from "@/lib/sendAsset";
import { isOfficialPresetToken, sameTokenAddress } from "@/lib/tokens";
import type { TokenBalance } from "@/lib/types";
import { FieldHint, inputBase } from "../ui";

export function AssetPicker({ asset, tokens, onPick }: {
  asset: SendAsset;
  tokens: TokenBalance[] | undefined;
  onPick: (asset: SendAsset) => void;
}) {
  const chain = useChain();
  const list = tokens ?? [];
  const address = asset.address;
  const removed = tokenRemoved(asset, tokens);
  const segments = [
    { label: "USDC", active: asset === BUILTIN_ASSETS.USDC, pick: () => { if (asset !== BUILTIN_ASSETS.USDC) onPick(BUILTIN_ASSETS.USDC); } },
    { label: "ETH", active: asset === BUILTIN_ASSETS.ETH, pick: () => { if (asset !== BUILTIN_ASSETS.ETH) onPick(BUILTIN_ASSETS.ETH); } },
  ];
  if (list.length > 0 || address !== null) {
    segments.push({
      label: t("기타 토큰", "Other"),
      active: address !== null,
      pick: () => {
        if (address === null && list.length > 0) onPick(tokenAsset(list[0]));
      },
    });
  }
  const official = (addr: string, symbol: string) => isOfficialPresetToken(chain.id, addr, symbol);

  return (
    <div className="space-y-2">
      <div className={cn(
        "grid gap-1 p-1 rounded-[var(--radius-control)] bg-bg border border-line",
        segments.length === 3 ? "grid-cols-3" : "grid-cols-2",
      )}>
        {segments.map(({ label, active, pick }) => (
          <button
            key={label}
            type="button"
            aria-pressed={active}
            onClick={pick}
            className={cn(
              "h-9 rounded-[var(--radius-control)] text-md tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              active ? "bg-surface text-ink-900 font-medium" : "text-ink-500 hover:text-ink-900",
            )}
          >
            {label}
          </button>
        ))}
      </div>
      {address !== null && (
        <>
          <select
            aria-label={t("보낼 토큰", "Token to send")}
            value={removed ? "" : address}
            onChange={(e) => {
              const next = list.find((tok) => sameTokenAddress(tok.address, e.target.value));
              if (next) onPick(tokenAsset(next));
            }}
            className={cn(inputBase, "text-md")}
          >
            {removed && <option value="" disabled>{t("토큰 선택", "Choose a token")}</option>}
            {!removed && list.length === 0 && <option value={address}>{asset.symbol}</option>}
            {list.map((tok) => (
              <option key={tok.address} value={tok.address}>
                {official(tok.address, tok.symbol)
                  ? tok.symbol
                  : `${tok.symbol} · ${shortenAddress(tok.address)}`}
              </option>
            ))}
          </select>
          {removed && (
            <FieldHint>
              {t(`홈에서 지운 토큰(${asset.symbol})은 보낼 수 없습니다.`,
                `${asset.symbol} was removed from Home and can't be sent.`)}
            </FieldHint>
          )}
        </>
      )}
    </div>
  );
}
