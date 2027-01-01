// 큰 창 거래 내역의 기간 선택과 좁은 폭용 보기 선택.

import { t } from "@/lib/i18n";
import type { ProjectGroup } from "@/lib/historyGroups";
import type { SellerSummary } from "@/lib/services";
import type { HistoryPeriod, ViewScope } from "@/screens/history/historyFilter";
import { Segmented } from "@/screens/settings/Rows";

export function PeriodPicker({
  period,
  onPick,
  compact = false,
}: {
  period: HistoryPeriod;
  onPick: (next: HistoryPeriod) => void;
  /** 좁은 왼쪽 패널에 들어가도록 이름을 줄인다. */
  compact?: boolean;
}) {
  return (
    <div role="group" aria-label={t("기간", "Period")} className="inline-flex max-w-full">
      <Segmented
        value={period}
        onPick={(v) => onPick(v as HistoryPeriod)}
        options={[
          { value: "all", label: t("전체", "All") },
          { value: "30d", label: compact ? t("30일", "30 days") : t("최근 30일", "Last 30 days") },
          { value: "3m", label: compact ? t("3개월", "3 months") : t("최근 3개월", "Last 3 months") },
        ]}
      />
    </div>
  );
}

export function ScopeSelect({
  scope,
  hasEntries,
  openProjectName,
  pastProjects,
  hasNoProject,
  sellers,
  sellerLabel,
  onPick,
}: {
  scope: ViewScope;
  hasEntries: boolean;
  openProjectName: string | null;
  pastProjects: ProjectGroup[];
  hasNoProject: boolean;
  sellers: SellerSummary[];
  sellerLabel: (s: SellerSummary) => string;
  onPick: (next: ViewScope) => void;
}) {
  const hasProjects = openProjectName !== null || pastProjects.length > 0;
  return (
    <select
      value={scope}
      onChange={(e) => onPick(e.target.value as ViewScope)}
      aria-label={t("거래 내역 보기 범위", "Transaction view scope")}
      className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
    >
      <option value="all">{t("전체 거래 내역", "All transactions")}</option>
      {(hasEntries || scope === "vault" || scope === "general") && (
        <>
          <option value="general">{t("일반 거래", "Regular transactions")}</option>
          <option value="vault">{t("온체인 금고", "On-chain vault")}</option>
        </>
      )}
      {openProjectName && <option value={`project:${openProjectName}`}>{openProjectName}</option>}
      {pastProjects.map((g) => (
        <option key={g.project} value={`project:${g.project}`}>
          {g.project}
        </option>
      ))}
      {hasProjects && hasNoProject && <option value="nojob">{t("미분류", "Uncategorized")}</option>}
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
  );
}
