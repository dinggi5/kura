// 큰 창 x402 서비스 2단 화면 왼쪽 목록 단(내장·사용자 추가 서비스 + 거래한 판매자).

import type { ReactNode } from "react";
import { Plus } from "lucide-react";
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
import { Eyebrow, IconButton, Library, LibraryItem, Loading } from "@/components/win";

export function ServiceLibrary({
  chainId,
  catalog,
  filteredCatalog,
  sellers,
  entriesLoaded,
  historyError,
  trusted,
  activeServiceId,
  activeSellerKey,
  filterChips,
  sellerLabel,
  onCollapse,
  onAdd,
  onPickService,
  onPickSeller,
  onRetryHistory,
}: {
  chainId: number;
  catalog: ServiceEntry[] | null;
  filteredCatalog: ServiceEntry[];
  sellers: SellerSummary[];
  entriesLoaded: boolean;
  historyError?: string | null;
  trusted: TrustedAddrs | null;
  activeServiceId: string | null;
  activeSellerKey: string | null;
  filterChips: ReactNode;
  sellerLabel: (s: SellerSummary) => string;
  onCollapse: () => void;
  onAdd: () => void;
  onPickService: (id: string) => void;
  onPickSeller: (key: string) => void;
  onRetryHistory?: () => void;
}) {
  return (
    <Library label={t("x402 서비스 목록", "x402 services list")} onCollapse={onCollapse}>
      <div className="px-3 mb-2 flex items-center justify-between gap-2">
        <Eyebrow>{t("x402 서비스", "x402 services")}</Eyebrow>
        <IconButton label={t("서비스 추가", "Add service")} onClick={onAdd} className="w-6 h-6">
          <Plus size={14} />
        </IconButton>
      </div>
      <div className="px-2 mb-3">{filterChips}</div>
      {catalog == null ? (
        <div className="px-3 py-2">
          <Loading />
        </div>
      ) : filteredCatalog.length === 0 ? (
        <p className="px-3 py-1.5 text-sm text-ink-500">
          {t("해당 분류의 서비스가 없습니다.", "No services in this category.")}
        </p>
      ) : (
        <ul className="flex flex-col gap-0.5">
          {filteredCatalog.map((item) => {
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

      <Eyebrow className="px-3 mt-6 mb-1.5">{t("거래한 판매자", "Past sellers")}</Eyebrow>
      {!entriesLoaded && historyError ? (
        <div className="px-3 py-1.5 space-y-1">
          <p className="text-sm text-danger break-words">
            {t("내역을 불러오지 못했습니다.", "Couldn't load history.")}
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
      ) : !entriesLoaded ? (
        <div className="px-3 py-2">
          <Loading />
        </div>
      ) : sellers.length === 0 ? (
        <p className="px-3 py-1.5 text-sm text-ink-500">{t("아직 결제 기록 없음", "No payments yet")}</p>
      ) : (
        <ul className="flex flex-col gap-0.5">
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
    </Library>
  );
}
