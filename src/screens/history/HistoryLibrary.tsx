// 큰 창 거래 내역 왼쪽 접기 패널 — 기간 · 전체·일반·금고 보기 · 프로젝트별 보기 + 기본 닫힘 «거래한 판매자» 목록.

import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import type { ProjectView } from "@/lib/agentTypes";
import { fmtUsdcSum, remainingUsdc, type ProjectGroup } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import { allowedPayTosFor, fmtSellerPaid, type SellerSummary } from "@/lib/services";
import type { TrustedAddrs } from "@/lib/types";
import { Eyebrow, Library, LibraryItem } from "@/components/win";
import type { HistoryPeriod, HistoryView, ViewScope } from "@/screens/history/historyFilter";
import { PeriodPicker } from "@/screens/history/HistoryFilters";

export function HistoryLibrary({
  chainId,
  scope,
  period,
  view,
  loading,
  plus,
  openProjectName,
  project,
  locked,
  pastProjects,
  trusted,
  sellerLabel,
  onPickScope,
  onPickPeriod,
  onCollapse,
}: {
  chainId: number;
  scope: ViewScope;
  period: HistoryPeriod;
  view: HistoryView;
  loading: boolean;
  plus: string;
  openProjectName: string | null;
  project: ProjectView | null;
  locked: boolean;
  pastProjects: ProjectGroup[];
  trusted: TrustedAddrs | null;
  sellerLabel: (s: SellerSummary) => string;
  onPickScope: (next: ViewScope) => void;
  onPickPeriod: (next: HistoryPeriod) => void;
  onCollapse: () => void;
}) {
  const { sellers } = view;
  const activeSellerKey = scope.startsWith("seller:") ? scope.slice(7) : null;
  const [sellersOpen, setSellersOpen] = useState(() => activeSellerKey !== null);

  useEffect(() => {
    if (activeSellerKey !== null) setSellersOpen(true);
  }, [activeSellerKey]);

  const hasProjects = Boolean(openProjectName || pastProjects.length > 0);

  return (
    <Library
      label={t("거래 내역 보기", "Transaction views")}
      onCollapse={onCollapse}
    >
      {view.hasEntries && (
        <div className="mb-5">
          <Eyebrow className="px-3 mb-1.5">{t("기간", "Period")}</Eyebrow>
          <PeriodPicker period={period} onPick={onPickPeriod} compact />
        </div>
      )}
      <Eyebrow className="px-3 mb-1.5">{t("보기", "Views")}</Eyebrow>
      <ul className="flex flex-col gap-0.5">
        <LibraryItem
          on={scope === "all"}
          onPick={() => onPickScope("all")}
          name={t("전체 거래 내역", "All transactions")}
          meta={
            loading
              ? "…"
              : t(
                  `${view.all.length}${plus}건 · ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC`,
                  `${view.all.length}${plus} · ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC`,
                )
          }
        />
        {view.hasEntries && (
          <>
            <LibraryItem
              on={scope === "general"}
              onPick={() => onPickScope("general")}
              name={t("일반 거래", "Regular transactions")}
              meta={t(
                `${view.general.length}${plus}건 · ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC`,
                `${view.general.length}${plus} · ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC`,
              )}
            />
            {/* 금고 자금 이동은 지출이 아니므로 금액 없이 건수만 보인다. */}
            <LibraryItem
              on={scope === "vault"}
              onPick={() => onPickScope("vault")}
              name={t("온체인 금고", "On-chain vault")}
              meta={t(`${view.vault.length}${plus}건`, `${view.vault.length}${plus}`)}
            />
          </>
        )}
      </ul>

      {hasProjects && (
        <>
          <Eyebrow className="mt-6 px-3 mb-1.5">{t("프로젝트", "Projects")}</Eyebrow>
          <ul className="flex flex-col gap-0.5">
            {openProjectName && project && (
              <LibraryItem
                accent={!locked}
                on={scope === `project:${openProjectName}`}
                onPick={() => onPickScope(`project:${openProjectName}`)}
                name={openProjectName}
                meta={
                  locked
                    ? t("긴급 잠금 중", "Emergency lock on")
                    : t(`${remainingUsdc(project.budget, project.spent)} 남음`, `${remainingUsdc(project.budget, project.spent)} left`)
                }
              />
            )}
            {pastProjects.map((g) => (
              <LibraryItem
                key={g.project}
                on={scope === `project:${g.project}`}
                onPick={() => onPickScope(`project:${g.project}`)}
                name={g.project}
                meta={t(
                  `${g.rows.length}${plus}건 · ${fmtUsdcSum(g.paidUsdc)}${plus} USDC`,
                  `${g.rows.length}${plus} · ${fmtUsdcSum(g.paidUsdc)}${plus} USDC`,
                )}
              />
            ))}
            {view.hasNoProject && (
              <LibraryItem
                on={scope === "nojob"}
                onPick={() => onPickScope("nojob")}
                name={t("미분류", "Uncategorized")}
                meta={t(
                  `${view.noProject.length}${plus}건 · ${fmtUsdcSum(view.paidNoProjectUsdc)}${plus} USDC`,
                  `${view.noProject.length}${plus} · ${fmtUsdcSum(view.paidNoProjectUsdc)}${plus} USDC`,
                )}
              />
            )}
          </ul>
        </>
      )}

      {sellers.length > 0 && (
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
                    onPick={() => onPickScope(`seller:${s.key}`)}
                    name={sellerLabel(s)}
                    meta={t(`${s.count}건 · ${fmtSellerPaid(s)}`, `${s.count} · ${fmtSellerPaid(s)}`)}
                    accent={allowed}
                  />
                );
              })}
            </ul>
          )}
        </div>
      )}
    </Library>
  );
}
