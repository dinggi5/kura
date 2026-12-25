// 큰 창 x402 서비스 2단 화면 왼쪽 고정 목록 단(내장 검증 예시 + 사용자 추가 서비스).

import { Plus } from "lucide-react";
import type { ServiceEntry } from "@/lib/catalog";
import { chainFromId } from "@/lib/chain";
import { t } from "@/lib/i18n";
import { categoryLabel, isCatalogOriginAllowed } from "@/lib/services";
import type { TrustedAddrs } from "@/lib/types";
import { Eyebrow, LibraryItem, Loading } from "@/components/win";

export function ServiceLibrary({
  chainId,
  catalog,
  trusted,
  activeServiceId,
  onAdd,
  onPickService,
}: {
  chainId: number;
  catalog: ServiceEntry[] | null;
  trusted: TrustedAddrs | null;
  activeServiceId: string | null;
  onAdd: () => void;
  onPickService: (id: string) => void;
}) {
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
    </nav>
  );
}
