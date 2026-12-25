// 큰 창 거래 내역 왼쪽 접기 패널 — 프로젝트별 보기 + 기본 닫힘 «거래한 판매자» 목록.

import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import type { ProjectView } from "@/lib/agentTypes";
import { fmtUsdcSum, remainingUsdc, type ProjectGroup } from "@/lib/historyGroups";
import { t } from "@/lib/i18n";
import { allowedPayTosFor, fmtSellerPaid, type SellerSummary } from "@/lib/services";
import type { TrustedAddrs } from "@/lib/types";
import { Eyebrow, Library, LibraryItem } from "@/components/win";

export function HistoryLibrary({
  chainId,
  scope,
  entriesCount,
  plus,
  paidAllUsdc,
  openProjectName,
  project,
  locked,
  pastProjects,
  noProjectCount,
  paidNoProjectUsdc,
  sellers,
  trusted,
  sellerLabel,
  onPickScope,
  onCollapse,
}: {
  chainId: number;
  scope: string;
  entriesCount: number | null;
  plus: string;
  paidAllUsdc: bigint;
  openProjectName: string | null;
  project: ProjectView | null;
  locked: boolean;
  pastProjects: ProjectGroup[];
  noProjectCount: number;
  paidNoProjectUsdc: bigint;
  sellers: SellerSummary[];
  trusted: TrustedAddrs | null;
  sellerLabel: (s: SellerSummary) => string;
  onPickScope: (next: string) => void;
  onCollapse: () => void;
}) {
  const activeSellerKey = scope.startsWith("seller:") ? scope.slice(7) : null;
  const [sellersOpen, setSellersOpen] = useState(() => activeSellerKey !== null);

  useEffect(() => {
    if (activeSellerKey !== null) setSellersOpen(true);
  }, [activeSellerKey]);

  const hasProjects = Boolean(openProjectName || pastProjects.length > 0);

  return (
    <Library
      label={t("프로젝트 및 거래한 판매자", "Projects and past sellers")}
      onCollapse={onCollapse}
    >
      <Eyebrow className="px-3 mb-1.5">
        {hasProjects ? t("프로젝트", "Projects") : t("보기", "Views")}
      </Eyebrow>
      <ul className="flex flex-col gap-0.5">
        <LibraryItem
          on={scope === "all"}
          onPick={() => onPickScope("all")}
          name={t("전체 거래 내역", "All transactions")}
          meta={
            entriesCount !== null
              ? t(
                  `${entriesCount}${plus}건 · ${fmtUsdcSum(paidAllUsdc)}${plus} USDC`,
                  `${entriesCount}${plus} · ${fmtUsdcSum(paidAllUsdc)}${plus} USDC`,
                )
              : "…"
          }
        />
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
        {hasProjects && noProjectCount > 0 && (
          <LibraryItem
            on={scope === "nojob"}
            onPick={() => onPickScope("nojob")}
            name={t("미분류", "Uncategorized")}
            meta={t(
              `${noProjectCount}${plus}건 · ${fmtUsdcSum(paidNoProjectUsdc)}${plus} USDC`,
              `${noProjectCount}${plus} · ${fmtUsdcSum(paidNoProjectUsdc)}${plus} USDC`,
            )}
          />
        )}
      </ul>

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
