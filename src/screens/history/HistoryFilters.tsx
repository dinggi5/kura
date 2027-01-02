// 큰 창 거래 내역의 기간 선택과 좁은 폭용 보기 선택.

import { cn } from "@/lib/cn";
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
  /** 좁은 왼쪽 패널(228px)에 넘치지 않게 짧은 라벨과 구분된 트랙을 쓴다. */
  compact?: boolean;
}) {
  if (compact) {
    const options: { value: HistoryPeriod; label: string }[] = [
      { value: "all", label: t("전체", "All") },
      { value: "30d", label: t("30일", "30d") },
      { value: "3m", label: t("3개월", "3m") },
    ];
    return (
      <div
        role="group"
        aria-label={t("기간", "Period")}
        className="grid grid-cols-3 gap-0.5 p-1 rounded-[var(--radius-control)] bg-bg border border-line"
      >
        {options.map((o) => {
          const active = o.value === period;
          return (
            <button
              key={o.value}
              type="button"
              aria-pressed={active}
              onClick={() => onPick(o.value)}
              className={cn(
                "h-8 px-1.5 rounded-[var(--radius-control)] text-sm transition-colors duration-[var(--duration-fast)]",
                "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ok/40",
                active ? "bg-surface text-ink-900 font-medium" : "text-ink-500 hover:text-ink-900",
              )}
            >
              {o.label}
            </button>
          );
        })}
      </div>
    );
  }
  return (
    <div role="group" aria-label={t("기간", "Period")} className="inline-flex max-w-full">
      <Segmented
        value={period}
        onPick={(v) => onPick(v as HistoryPeriod)}
        options={[
          { value: "all", label: t("전체", "All") },
          { value: "30d", label: t("최근 30일", "Last 30 days") },
          { value: "3m", label: t("최근 3개월", "Last 3 months") },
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
