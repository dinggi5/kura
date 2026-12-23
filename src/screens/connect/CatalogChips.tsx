// AI 예산 폼용 검증된 예시 판매자 origin 칩 — 클릭 시 허용 판매자 입력에 origin을 추가·제거한다.

import { useEffect, useMemo, useState } from "react";
import { Check } from "lucide-react";
import { cn } from "@/lib/cn";
import {
  loadServiceCatalog,
  normalizeSellerOrigin,
  splitSellerLines,
  toggleSellerOrigin,
  uniqueCatalogOrigins,
  type ServiceEntry,
} from "@/lib/catalog";
import { useChain } from "@/lib/chain";
import { t } from "@/lib/i18n";

export function CatalogChips({
  value,
  maxSellers,
  onChange,
}: {
  value: string;
  maxSellers: number;
  onChange: (next: string) => void;
}) {
  const chain = useChain();
  const [entries, setEntries] = useState<ServiceEntry[]>([]);

  useEffect(() => {
    let alive = true;
    loadServiceCatalog().then((list) => {
      if (alive) setEntries(list);
    });
    return () => {
      alive = false;
    };
  }, []);

  const origins = useMemo(() => uniqueCatalogOrigins(entries, chain.id), [entries, chain.id]);
  const currentItems = useMemo(() => splitSellerLines(value), [value]);
  const selectedKeys = useMemo(
    () => new Set(currentItems.map(normalizeSellerOrigin)),
    [currentItems],
  );
  const atLimit = currentItems.length >= maxSellers;

  if (origins.length === 0) return null;

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap gap-1.5">
        {origins.map((item) => {
          const selected = selectedKeys.has(normalizeSellerOrigin(item.origin));
          const disabled = !selected && atLimit;
          return (
            <button
              key={item.origin}
              type="button"
              disabled={disabled}
              aria-pressed={selected}
              title={item.origin}
              onClick={() => onChange(toggleSellerOrigin(value, item.origin, maxSellers))}
              className={cn(
                "inline-flex items-center gap-1 px-2.5 py-1 rounded-[var(--radius-pill)]",
                "text-sm font-medium tracking-tight",
                "transition-colors duration-[var(--duration-base)]",
                "disabled:opacity-40 disabled:cursor-not-allowed",
                selected
                  ? "bg-ok-tint text-ok"
                  : "bg-surface text-ink-700 hover:not-disabled:bg-surface-hover hover:not-disabled:text-ink-900",
              )}
            >
              {selected && <Check size={12} aria-hidden />}
              <span>{item.label}</span>
            </button>
          );
        })}
      </div>
      <p className="text-sm leading-snug text-ink-500">
        {t(
          "검증된 예시 목록이며 선택해도 자동 승인이나 자동 신뢰를 주지 않습니다.",
          "Verified examples only — selecting one does not grant auto-approval or auto-trust.",
        )}
      </p>
    </div>
  );
}
