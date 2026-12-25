// 거래 내역 화면 — 큰 창은 스위스 그리드 4열 좌측 축 정렬 + 인라인 상세 펼침(+ 프로젝트 있을 때 2단 목록),
// 팝오버(420px)는 기존 컴팩트 카드 목록을 유지한다.

import { AnimatePresence } from "framer-motion";
import { useEffect, useMemo, useState } from "react";
import { Download, Loader2, PanelLeft } from "lucide-react";
import type { ProjectView } from "@/lib/agentTypes";
import { fmtExact } from "@/lib/format";
import {
  fmtUsdcSum,
  groupByProject,
  paidTodayCount,
  remainingRatio,
  remainingUsdc,
  type HistoryScope,
} from "@/lib/historyGroups";
import type { HistoryEntry } from "@/lib/types";
import {
  Empty,
  Eyebrow,
  Gauge,
  GhostButton,
  IconButton,
  Library,
  LibraryItem,
  Loading,
  PageTitle,
  usePref,
  useWidth,
} from "@/components/win";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { SavingsLine } from "@/screens/history/HistoryExtras";
import { ExportPanel } from "@/screens/history/ExportPanel";
import { HistoryList } from "@/screens/history/HistoryList";
import { PopoverHistory } from "@/screens/history/PopoverHistory";

export function HistoryScreen({
  entries,
  project,
  locked = false,
  onEndProject,
  projectEndBusy = false,
  projectEndError = null,
  error,
  onRetry,
  onMore,
  partial,
  onClose,
}: {
  entries: HistoryEntry[] | null;
  project?: ProjectView | null;
  locked?: boolean;
  onEndProject?: () => void;
  projectEndBusy?: boolean;
  projectEndError?: string | null;
  error?: string | null;
  onRetry?: () => void;
  onMore?: () => void;
  partial?: number;
  onClose: () => void;
}) {
  if (isWindow) {
    return (
      <WindowHistory
        entries={entries}
        project={project ?? null}
        locked={locked}
        onEndProject={onEndProject}
        projectEndBusy={projectEndBusy}
        projectEndError={projectEndError}
        error={error}
        onRetry={onRetry}
        onMore={onMore}
        partial={partial}
      />
    );
  }
  return (
    <PopoverHistory
      entries={entries}
      error={error}
      onRetry={onRetry}
      onMore={onMore}
      onClose={onClose}
    />
  );
}

function WindowHistory({
  entries,
  project,
  locked,
  onEndProject,
  projectEndBusy,
  projectEndError,
  error,
  onRetry,
  onMore,
  partial,
}: {
  entries: HistoryEntry[] | null;
  project: ProjectView | null;
  locked: boolean;
  onEndProject?: () => void;
  projectEndBusy: boolean;
  projectEndError: string | null;
  error?: string | null;
  onRetry?: () => void;
  onMore?: () => void;
  partial?: number;
}) {
  const [pageRef, pageW] = useWidth<HTMLDivElement>();
  const wide = pageW >= 690;
  const [lib, setLib] = usePref<"open" | "closed">("history.lib", "open");
  const [scope, setScope] = useState<HistoryScope>("all");
  const [exporting, setExporting] = useState(false);

  const grouped = useMemo(
    () => (entries ? groupByProject(entries) : { projects: [], noProject: [], paidAllUsdc: 0n, paidNoProjectUsdc: 0n }),
    [entries],
  );
  const openProjectName = project?.project.trim() || null;
  const pastProjects = useMemo(
    () => grouped.projects.filter((g) => g.project !== openProjectName),
    [grouped.projects, openProjectName],
  );
  const hasProjects = Boolean(openProjectName || grouped.projects.length > 0);
  const showLib = hasProjects && wide && lib === "open";

  const scopeProject = scope.startsWith("project:") ? scope.slice(8) : null;
  const scopeLost =
    entries !== null &&
    ((scopeProject !== null && scopeProject !== openProjectName && !grouped.projects.some((g) => g.project === scopeProject)) ||
      (scope === "nojob" && grouped.noProject.length === 0));

  useEffect(() => {
    if (scopeLost) setScope("all");
  }, [scopeLost]);

  useEffect(() => {
    if (scope === "nojob") setExporting(false);
  }, [scope]);

  const plus = partial ? "+" : "";

  const visibleEntries = useMemo(() => {
    if (entries === null) return null;
    if (scope === "all") return [...entries].sort((a, b) => b.ts - a.ts);
    if (scope === "nojob") return grouped.noProject;
    return grouped.projects.find((g) => g.project === scopeProject)?.rows ?? [];
  }, [entries, scope, scopeProject, grouped]);

  const todayCount = paidTodayCount(entries);
  const activeGroup = scopeProject ? grouped.projects.find((g) => g.project === scopeProject) ?? null : null;
  const isOpenScope = Boolean(scopeProject && scopeProject === openProjectName && project);

  const scopeSwitcher =
    hasProjects && wide && lib === "closed" ? (
      <div className="mb-6 flex items-center">
        <IconButton label={t("목록 펼치기", "Show list")} onClick={() => setLib("open")}>
          <PanelLeft size={15} />
        </IconButton>
      </div>
    ) : hasProjects && !wide ? (
      <div className="mb-6 flex items-center gap-2">
        <select
          value={scope}
          onChange={(e) => setScope(e.target.value as HistoryScope)}
          aria-label={t("프로젝트 범위", "Project scope")}
          className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
        >
          <option value="all">{t("전체 거래 내역", "All transactions")}</option>
          {openProjectName && <option value={`project:${openProjectName}`}>{openProjectName}</option>}
          {pastProjects.map((g) => (
            <option key={g.project} value={`project:${g.project}`}>
              {g.project}
            </option>
          ))}
          {grouped.noProject.length > 0 && <option value="nojob">{t("미분류", "Uncategorized")}</option>}
        </select>
      </div>
    ) : null;

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {showLib && (
        <Library label={t("프로젝트별 거래 내역", "Transactions by project")} onCollapse={() => setLib("closed")}>
          <Eyebrow className="px-3 mb-1.5">{t("프로젝트", "Projects")}</Eyebrow>
          <ul className="flex flex-col gap-0.5">
            <LibraryItem
              on={scope === "all"}
              onPick={() => setScope("all")}
              name={t("전체 거래 내역", "All transactions")}
              meta={
                entries
                  ? t(
                      `${entries.length}${plus}건 · ${fmtUsdcSum(grouped.paidAllUsdc)}${plus} USDC`,
                      `${entries.length}${plus} · ${fmtUsdcSum(grouped.paidAllUsdc)}${plus} USDC`,
                    )
                  : "…"
              }
            />
            {openProjectName && project && (
              <LibraryItem
                accent={!locked}
                on={scope === `project:${openProjectName}`}
                onPick={() => setScope(`project:${openProjectName}`)}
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
                onPick={() => setScope(`project:${g.project}`)}
                name={g.project}
                meta={t(
                  `${g.rows.length}${plus}건 · ${fmtUsdcSum(g.paidUsdc)}${plus} USDC`,
                  `${g.rows.length}${plus} · ${fmtUsdcSum(g.paidUsdc)}${plus} USDC`,
                )}
              />
            ))}
            {grouped.noProject.length > 0 && (
              <LibraryItem
                on={scope === "nojob"}
                onPick={() => setScope("nojob")}
                name={t("미분류", "Uncategorized")}
                meta={t(
                  `${grouped.noProject.length}${plus}건 · ${fmtUsdcSum(grouped.paidNoProjectUsdc)}${plus} USDC`,
                  `${grouped.noProject.length}${plus} · ${fmtUsdcSum(grouped.paidNoProjectUsdc)}${plus} USDC`,
                )}
              />
            )}
          </ul>
        </Library>
      )}

      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-14 pb-12">
        <div className="max-w-[840px]">
          {scopeSwitcher}

          {scope === "all" ? (
            <PageTitle
              title={t("거래 내역", "History")}
              sub={
                <span className="num">
                  {entries === null
                    ? t("불러오는 중…", "Loading…")
                    : t(`오늘 출금·정산 ${partial ? `${todayCount}+` : todayCount}건`, `Today: ${partial ? `${todayCount}+` : todayCount} paid`)}
                </span>
              }
              aside={
                <GhostButton active={exporting} onClick={() => setExporting((v) => !v)}>
                  <Download size={13} />
                  {t("내보내기", "Export")}
                </GhostButton>
              }
            />
          ) : scope === "nojob" ? (
            <PageTitle
              title={t("미분류", "Uncategorized")}
              sub={t("프로젝트가 지정되지 않은 거래입니다.", "Transactions not assigned to a project.")}
            />
          ) : (
            <div>
              <Eyebrow className="mb-1">
                {isOpenScope ? t("진행 중인 프로젝트", "Project in progress") : t("지난 프로젝트", "Past project")}
              </Eyebrow>
              <PageTitle
                title={scopeProject!}
                sub={
                  activeGroup ? (
                    <span className="num">
                      {t(
                        `${activeGroup.rows.length}${plus}건 · 정산 ${fmtUsdcSum(activeGroup.paidUsdc)}${plus} USDC`,
                        `${activeGroup.rows.length}${plus} transactions · ${fmtUsdcSum(activeGroup.paidUsdc)}${plus} USDC settled`,
                      )}
                    </span>
                  ) : (
                    t("아직 결제 없음", "No payments yet")
                  )
                }
                aside={
                  <>
                    <GhostButton active={exporting} onClick={() => setExporting((v) => !v)}>
                      <Download size={13} />
                      {t("내보내기", "Export")}
                    </GhostButton>
                    {isOpenScope && onEndProject && (
                      <GhostButton onClick={onEndProject} disabled={projectEndBusy}>
                        {projectEndBusy && <Loader2 size={13} className="animate-spin" />}
                        {t("끝내기", "End")}
                      </GhostButton>
                    )}
                  </>
                }
              />
              {isOpenScope && project && (
                <div className="mt-6 max-w-[440px]">
                  <Gauge
                    title={t("프로젝트 예산", "Project budget")}
                    total={`${fmtExact(project.budget)} USDC`}
                    value={
                      locked
                        ? t("긴급 잠금 중 · 결제 멈춤", "Emergency lock on · paused")
                        : t(`${remainingUsdc(project.budget, project.spent)} USDC 남음`, `${remainingUsdc(project.budget, project.spent)} USDC left`)
                    }
                    fill={locked ? 0 : remainingRatio(project.budget, project.spent)}
                    muted={locked}
                  />
                  {projectEndError && (
                    <p role="alert" className="mt-2 text-sm text-danger break-words">{projectEndError}</p>
                  )}
                </div>
              )}
            </div>
          )}

          <div className="mt-5">
            <AnimatePresence initial={false}>
              {exporting && scope !== "nojob" && <ExportPanel key="export" initialProject={scopeProject ?? ""} />}
            </AnimatePresence>
            <SavingsLine />
          </div>

          <div className="mt-6">
            {entries === null && error ? (
              <div className="space-y-3 py-6">
                <p className="text-md font-medium text-ink-900">
                  {t("거래 내역을 불러오지 못했습니다.", "Couldn't load transaction history.")}
                </p>
                <p className="text-sm text-danger break-words">{error}</p>
                {onRetry && (
                  <GhostButton onClick={onRetry}>{t("다시 시도", "Retry")}</GhostButton>
                )}
              </div>
            ) : visibleEntries === null ? (
              <Loading />
            ) : visibleEntries.length === 0 ? (
              <Empty
                title={t("아직 거래 내역이 없습니다.", "No transactions yet.")}
                body={t(
                  "받은 돈, 보낸 결제와 송금, 막힌 시도가 여기에 쌓입니다.",
                  "Money you receive, payments and transfers you send, and blocked attempts show up here.",
                )}
              />
            ) : (
              <>
                <HistoryList entries={visibleEntries} />
                {error && (
                  <div className="mt-5 flex items-center justify-between gap-3 rounded-[var(--radius-control)] bg-danger-tint px-4 py-3 text-sm text-danger">
                    <span className="min-w-0 truncate">{error}</span>
                    {onRetry && (
                      <button type="button" onClick={onRetry} className="shrink-0 font-medium underline underline-offset-2">
                        {t("다시 시도", "Retry")}
                      </button>
                    )}
                  </div>
                )}
                {onMore && !error && (
                  <button
                    type="button"
                    onClick={onMore}
                    className="mt-5 text-sm font-medium text-ink-500 hover:text-ink-900 underline underline-offset-2 transition-colors"
                  >
                    {t("더 오래된 기록 보기", "Load older transactions")}
                  </button>
                )}
              </>
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
