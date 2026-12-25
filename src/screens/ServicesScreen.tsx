// 큰 창 «x402 서비스» 2단 탐색 화면 — 오프라인 정적 카탈로그 + 로컬 거래 판매자 집계.
// 화면을 열 때 외부 판매자 서버로 자동 요청을 보내지 않는다.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { PanelLeft } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import { cn } from "@/lib/cn";
import { loadServiceCatalog, type ServiceEntry } from "@/lib/catalog";
import { chainFromId, useChain } from "@/lib/chain";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import {
  allowedPayTosFor,
  categoryLabel,
  fmtSellerPaid,
  isCatalogOriginAllowed,
  matchesServiceGroup,
  sellersOf,
  SERVICE_GROUPS,
  type ServiceGroupId,
} from "@/lib/services";
import { useSync } from "@/lib/sync";
import type { HistoryEntry, TrustedAddrs } from "@/lib/types";
import { useSealContext } from "@/screens/wallet/useSeal";
import { Empty, Eyebrow, IconButton, Library, LibraryItem, Loading, usePref, useWidth } from "@/components/win";
import { SellerDetail } from "./services/SellerDetail";
import { ServiceDetail } from "./services/ServiceDetail";

type Selection = { kind: "catalog"; id: string } | { kind: "seller"; key: string };

export function ServicesScreen({
  entries,
  historyError,
  onRetryHistory,
  partial,
  onMore,
}: {
  entries: HistoryEntry[] | null;
  historyError?: string | null;
  onRetryHistory?: () => void;
  partial?: number;
  onMore?: () => void;
}) {
  const chain = useChain();
  const seal = useSealContext();
  const { nameOf } = useAddressBook();
  const [pageRef, pageW] = useWidth<HTMLDivElement>();
  const wide = pageW >= 690;
  const [lib, setLib] = usePref<"open" | "closed">("services.lib", "open");
  const showLib = wide && lib === "open";

  const [catalog, setCatalog] = useState<ServiceEntry[] | null>(null);
  const [trusted, setTrusted] = useState<TrustedAddrs | null>(null);
  const [group, setGroup] = useState<ServiceGroupId>("all");
  const [picked, setPicked] = useState<Selection | null>(null);
  const trustedSeq = useRef(0);

  useEffect(() => {
    let alive = true;
    loadServiceCatalog().then((list) => {
      if (alive) setCatalog(list);
    });
    return () => {
      alive = false;
    };
  }, []);

  const loadTrusted = useCallback(() => {
    const seq = ++trustedSeq.current;
    invoke<TrustedAddrs>("get_trusted_addrs")
      .then((res) => {
        if (trustedSeq.current === seq) setTrusted(res);
      })
      .catch(() => {
        if (trustedSeq.current === seq) setTrusted({ chain_id: chain.id, addrs: [], sellers: [] });
      });
  }, [chain.id]);

  useEffect(() => {
    loadTrusted();
    return () => {
      trustedSeq.current += 1;
    };
  }, [loadTrusted, seal.check?.digest]);

  // 승인 창에서 판매자를 신뢰하거나 다른 창에서 변경한 경우 허용 상태를 즉시 동기화한다.
  useSync(loadTrusted);
  useEffect(() => {
    const off = listen<number>("history-changed", loadTrusted);
    return () => {
      void off.then((stop) => stop());
    };
  }, [loadTrusted]);

  // 활성 체인 서비스를 먼저 보여 주되, 다른 체인 예시도 탐색할 수 있게 유지한다.
  const sortedCatalog = useMemo(() => {
    if (!catalog) return [];
    return [...catalog].sort((a, b) => {
      const aHere = a.chain_id === chain.id ? 0 : 1;
      const bHere = b.chain_id === chain.id ? 0 : 1;
      return aHere - bHere;
    });
  }, [catalog, chain.id]);

  const filteredCatalog = useMemo(
    () => sortedCatalog.filter((entry) => matchesServiceGroup(entry, group)),
    [sortedCatalog, group],
  );

  const sellers = useMemo(() => (entries ? sellersOf(entries) : []), [entries]);

  const activeSelection: Selection | null = useMemo(() => {
    if (picked?.kind === "catalog" && filteredCatalog.some((s) => s.id === picked.id)) return picked;
    if (picked?.kind === "seller" && sellers.some((s) => s.key === picked.key)) return picked;
    if (filteredCatalog[0]) return { kind: "catalog", id: filteredCatalog[0].id };
    if (group !== "all") return null;
    if (sellers[0]) return { kind: "seller", key: sellers[0].key };
    return null;
  }, [picked, filteredCatalog, group, sellers]);

  const activeService =
    activeSelection?.kind === "catalog"
      ? filteredCatalog.find((s) => s.id === activeSelection.id) ?? null
      : null;
  const activeSeller =
    activeSelection?.kind === "seller"
      ? sellers.find((s) => s.key === activeSelection.key) ?? null
      : null;

  const sellerLabel = (s: (typeof sellers)[number]) =>
    s.host || (s.payTos[0] ? nameOf(s.payTos[0]) : null) || shortenAddress(s.key);

  const filterChips = (
    <div className="flex flex-wrap gap-1" role="group" aria-label={t("서비스 카테고리", "Service category")}>
      {SERVICE_GROUPS.map((g) => {
        const active = group === g.id;
        return (
          <button
            key={g.id}
            type="button"
            aria-pressed={active}
            onClick={() => setGroup(g.id)}
            className={cn(
              "px-2.5 py-0.5 rounded-[var(--radius-pill)] text-sm transition-colors duration-[var(--duration-fast)]",
              active
                ? "bg-ok text-ok-fg font-semibold"
                : "bg-surface-hover text-ink-500 hover:text-ink-900",
            )}
          >
            {g.label()}
          </button>
        );
      })}
    </div>
  );

  const compactBar =
    wide && lib === "closed" ? (
      <div className="mb-6 flex items-center">
        <IconButton label={t("목록 펼치기", "Show list")} onClick={() => setLib("open")}>
          <PanelLeft size={15} />
        </IconButton>
      </div>
    ) : !wide ? (
      <div className="mb-6 flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <select
            value={
              activeSelection
                ? `${activeSelection.kind}:${activeSelection.kind === "catalog" ? activeSelection.id : activeSelection.key}`
                : ""
            }
            onChange={(e) => {
              const v = e.target.value;
              if (v.startsWith("catalog:")) {
                const id = v.slice(8);
                if (!filteredCatalog.some((s) => s.id === id)) setGroup("all");
                setPicked({ kind: "catalog", id });
              } else if (v.startsWith("seller:")) {
                setPicked({ kind: "seller", key: v.slice(7) });
              }
            }}
            aria-label={t("x402 서비스 및 판매자 선택", "Select x402 service or seller")}
            className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
          >
            {activeSelection === null && (
              <option value="" disabled>
                {t("선택할 항목 없음", "No matching items")}
              </option>
            )}
            <optgroup label={t("검증된 x402 서비스", "Verified x402 services")}>
              {sortedCatalog.map((item) => (
                <option key={item.id} value={`catalog:${item.id}`}>
                  {chainFromId(item.chain_id).testnet
                    ? `${item.name} (${t("테스트넷", "Testnet")})`
                    : item.name}
                </option>
              ))}
            </optgroup>
            {sellers.length > 0 && (
              <optgroup label={t("거래한 판매자", "Past sellers")}>
                {sellers.map((s) => (
                  <option key={s.key} value={`seller:${s.key}`}>
                    {sellerLabel(s)}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
        </div>
        {filterChips}
      </div>
    ) : null;

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {showLib && (
        <Library label={t("x402 서비스 목록", "x402 services list")} onCollapse={() => setLib("closed")}>
          <Eyebrow className="px-3 mb-2">{t("x402 서비스", "x402 services")}</Eyebrow>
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
                  item.chain_id === chain.id && isCatalogOriginAllowed(item.origin, trusted, chain.id);
                const cat = categoryLabel(item.category);
                const meta =
                  targetChain.testnet && item.category !== "test"
                    ? `${cat} · ${t("테스트넷", "Testnet")} · ~${item.approx_usdc} USDC`
                    : `${cat} · ~${item.approx_usdc} USDC`;
                return (
                  <LibraryItem
                    key={item.id}
                    on={activeService?.id === item.id}
                    onPick={() => setPicked({ kind: "catalog", id: item.id })}
                    name={item.name}
                    meta={meta}
                    accent={isAllowed}
                  />
                );
              })}
            </ul>
          )}

          <Eyebrow className="px-3 mt-6 mb-1.5">{t("거래한 판매자", "Past sellers")}</Eyebrow>
          {entries == null && historyError ? (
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
          ) : entries == null ? (
            <div className="px-3 py-2">
              <Loading />
            </div>
          ) : sellers.length === 0 ? (
            <p className="px-3 py-1.5 text-sm text-ink-500">{t("아직 결제 기록 없음", "No payments yet")}</p>
          ) : (
            <ul className="flex flex-col gap-0.5">
              {sellers.map((s) => {
                const allowed = allowedPayTosFor(s, trusted, chain.id).length > 0;
                return (
                  <LibraryItem
                    key={s.key}
                    on={activeSeller?.key === s.key}
                    onPick={() => setPicked({ kind: "seller", key: s.key })}
                    name={sellerLabel(s)}
                    meta={t(`${s.count}건 · ${fmtSellerPaid(s)}`, `${s.count} · ${fmtSellerPaid(s)}`)}
                    accent={allowed}
                  />
                );
              })}
            </ul>
          )}
        </Library>
      )}

      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-14 pb-12">
        <div className="max-w-[760px]">
          {compactBar}
          {activeService ? (
            <ServiceDetail
              service={activeService}
              allowed={
                activeService.chain_id === chain.id &&
                isCatalogOriginAllowed(activeService.origin, trusted, chain.id)
              }
            />
          ) : activeSeller ? (
            <SellerDetail
              seller={activeSeller}
              allowedPayTos={allowedPayTosFor(activeSeller, trusted, chain.id)}
              partial={partial}
              onMore={onMore}
            />
          ) : catalog == null ? (
            <Loading />
          ) : (
            <Empty title={t("표시할 x402 서비스가 없습니다.", "No x402 services to show.")} />
          )}
        </div>
      </section>
    </div>
  );
}
