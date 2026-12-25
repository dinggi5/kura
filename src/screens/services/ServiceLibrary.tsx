// 큰 창 x402 서비스 2단 화면 왼쪽 고정 목록 단(내장·사용자 추가 서비스 + 기록이 있을 때만 접힘 거래 판매자).

import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Plus } from "lucide-react";
import type { ServiceEntry } from "@/lib/catalog";
import { chainFromId } from "@/lib/chain";
import { t } from "@/lib/i18n";
import {
  allowedPayTosFor,
  categoryLabel,
  fmtSellerPaid,
  isCatalogOriginAllowed,
  type SellerSummary,
} from "@/lib/services";
import type { TrustedAddrs } from "@/lib/types";
import { Eyebrow, LibraryItem, Loading } from "@/components/win";

export function ServiceLibrary({
  chainId,
  catalog,
  sellers,
  historyError,
  trusted,
  activeServiceId,
  activeSellerKey,
  sellerLabel,
  onAdd,
  onPickService,
  onPickSeller,
  onRetryHistory,
}: {
  chainId: number;
  catalog: ServiceEntry[] | null;
  sellers: SellerSummary[];
  historyError?: string | null;
  trusted: TrustedAddrs | null;
  activeServiceId: string | null;
  activeSellerKey: string | null;
  sellerLabel: (s: SellerSummary) => string;
  onAdd: () => void;
  onPickService: (id: string) => void;
  onPickSeller: (key: string) => void;
  onRetryHistory?: () => void;
}) {
  const [sellersOpen, setSellersOpen] = useState(() => activeSellerKey !== null);
  useEffect(() => {
    if (activeSellerKey !== null) setSellersOpen(true);
  }, [activeSellerKey]);

  return (
    <nav
      aria-label={t("x402 서비스 목록", "x402 services list")}
      className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-14 pb-6 flex flex-col"
    >
      <div className="px-3 mb-2.5 flex items-center justify-between gap-2">
        <Eyebrow>{t("x402 서비스", "x402 services")}</Eyebrow>
        <button
          type="button"
          onClick={onAdd}
          aria-label={t("x402 서비스 추가", "Add x402 service")}
          className="inline-flex items-center gap-1 h-7 px-2.5 rounded-[var(--radius-pill)] text-sm font-semibold text-ok bg-ok-tint hover:bg-ok/25 transition-colors duration-[var(--duration-fast)]"
        >
          <Plus size={13} aria-hidden />
          {t("추가", "Add")}
        </button>
      </div>
      {catalog == null ? (
        <div className="px-3 py-2">
          <Loading />
        </div>
      ) : catalog.length === 0 ? (
        <p className="px-3 py-1.5 text-sm text-ink-500">
          {t("표시할 서비스가 없습니다.", "No services to show.")}
        </p>
      ) : (
        <ul className="flex flex-col gap-0.5">
          {catalog.map((item) => {
            const targetChain = chainFromId(item.chain_id);
            const isAllowed =
              item.chain_id === chainId && isCatalogOriginAllowed(item.origin, trusted, chainId);
            const metaParts = [categoryLabel(item.category)];
            if (targetChain.testnet && item.category !== "test") {
              metaParts.push(t("테스트넷", "Testnet"));
            }
            if (item.approx_usdc) {
              metaParts.push(`~${item.approx_usdc} USDC`);
            }
            return (
              <LibraryItem
                key={item.id}
                on={activeServiceId === item.id}
                onPick={() => onPickService(item.id)}
                name={item.name}
                meta={metaParts.join(" · ")}
                accent={isAllowed}
              />
            );
          })}
        </ul>
      )}

      {sellers.length === 0 && historyError ? (
        <div className="mt-6 px-3 py-1.5 space-y-1">
          <p role="alert" className="text-sm text-danger break-words">
            {t("거래 기록을 불러오지 못했습니다.", "Couldn't load past sellers.")}
          </p>
          {onRetryHistory && (
            <button
              type="button"
              onClick={onRetryHistory}
              className="text-sm font-medium text-ink-700 underline underline-offset-2 hover:text-ink-900"
            >
              {t("다시 시도", "Retry")}
            </button>
          )}
        </div>
      ) : sellers.length > 0 ? (
        <div className="mt-6">
          <button
            type="button"
            onClick={() => setSellersOpen((v) => !v)}
            aria-expanded={sellersOpen}
            className="w-full px-3 py-1.5 flex items-center justify-between gap-2 text-sm font-semibold text-ink-500 hover:text-ink-900 transition-colors"
          >
            <span className="truncate">
              {t(`거래한 판매자 (${sellers.length})`, `Past sellers (${sellers.length})`)}
            </span>
            {sellersOpen ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden />}
          </button>
          {sellersOpen && (
            <ul className="mt-1 flex flex-col gap-0.5">
              {sellers.map((s) => {
                const allowed = allowedPayTosFor(s, trusted, chainId).length > 0;
                return (
                  <LibraryItem
                    key={s.key}
                    on={activeSellerKey === s.key}
                    onPick={() => onPickSeller(s.key)}
                    name={sellerLabel(s)}
                    meta={t(`${s.count}건 · ${fmtSellerPaid(s)}`, `${s.count} · ${fmtSellerPaid(s)}`)}
                    accent={allowed}
                  />
                );
              })}
            </ul>
          )}
        </div>
      ) : null}
    </nav>
  );
}
