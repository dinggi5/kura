// 거래 내역 화면 — 큰 창은 스위스 그리드 4열 좌측 축 정렬 + 인라인 상세 펼침(+ 접기 패널에 보기·기간·프로젝트·거래한 판매자),
// 팝오버(420px)는 기존 컴팩트 카드 목록을 유지한다.

import { AnimatePresence } from "framer-motion";
import { useEffect, useMemo, useState } from "react";
import { Download, Loader2, PanelLeft } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import type { ProjectView } from "@/lib/agentTypes";
import { useChain } from "@/lib/chain";
import { fmtExact, shortenAddress } from "@/lib/format";
import {
  fmtUsdcSum,
  paidTodayCount,
  remainingRatio,
  remainingUsdc,
} from "@/lib/historyGroups";
import { allowedPayTosFor } from "@/lib/services";
import { useTrusted } from "@/lib/useTrusted";
import type { HistoryEntry } from "@/lib/types";
import {
  Eyebrow,
  Gauge,
  GhostButton,
  IconButton,
  PageTitle,
  usePref,
  useWidth,
} from "@/components/win";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useSealContext } from "@/screens/wallet/useSeal";
import { SavingsLine } from "@/screens/history/HistoryExtras";
import { ExportPanel } from "@/screens/history/ExportPanel";
import { canExportScope, rowsInScope } from "@/screens/history/historyFilter";
import { PeriodPicker, ScopeSelect } from "@/screens/history/HistoryFilters";
import { HistoryLibrary } from "@/screens/history/HistoryLibrary";
import { HistoryErrorBar, HistoryRecords } from "@/screens/history/HistoryRecords";
import { PopoverHistory } from "@/screens/history/PopoverHistory";
import { SellerDetail } from "@/screens/history/SellerDetail";
import { useHistoryView } from "@/screens/history/useHistoryView";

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
  const chain = useChain();
  const seal = useSealContext();
  const { nameOf } = useAddressBook();
  const [pageRef, pageW] = useWidth<HTMLDivElement>();
  const wide = pageW >= 690;
  // 거래 내역 왼쪽 패널은 기본적으로 닫아 두고 필요할 때 펼쳐 본다.
  const [lib, setLib] = usePref<"open" | "closed">("history.panel", "closed");
  const [exporting, setExporting] = useState(false);
  const trusted = useTrusted(chain.id, seal.check?.digest);

  const openProjectName = project?.project.trim() || null;
  const { scope, setScope, period, setPeriod, view } = useHistoryView(entries, openProjectName);
  const { sellers, hasEntries } = view;
  const pastProjects = useMemo(
    () => view.projects.filter((g) => g.project !== openProjectName),
    [view.projects, openProjectName],
  );
  const hasSidebar = hasEntries || openProjectName !== null;
  const showLib = hasSidebar && wide && lib === "open";

  const scopeProject = scope.startsWith("project:") ? scope.slice(8) : null;
  const scopeSeller = scope.startsWith("seller:") ? scope.slice(7) : null;
  const activeSeller = scopeSeller ? sellers.find((s) => s.key === scopeSeller) ?? null : null;

  const canExport = canExportScope(scope, period);
  useEffect(() => {
    if (!canExport) setExporting(false);
  }, [canExport]);

  const scopePartial = view.coversPeriod ? undefined : partial;
  const scopeMore = view.coversPeriod ? undefined : onMore;
  const plus = scopePartial ? "+" : "";
  const visibleEntries = useMemo(
    () => (entries === null ? null : rowsInScope(view, scope)),
    [entries, view, scope],
  );

  const sellerLabel = (s: (typeof sellers)[number]) =>
    s.host || (s.payTos[0] ? nameOf(s.payTos[0]) : null) || shortenAddress(s.key);

  const todayCount = paidTodayCount(entries);
  const activeGroup = scopeProject ? view.projects.find((g) => g.project === scopeProject) ?? null : null;
  const isOpenScope = Boolean(scopeProject && scopeProject === openProjectName && project);

  const exportButton = canExport && (
    <GhostButton active={exporting} onClick={() => setExporting((v) => !v)}>
      <Download size={13} />
      {t("내보내기", "Export")}
    </GhostButton>
  );

  const scopeSwitcher =
    hasSidebar && !showLib ? (
      <div className="mb-6 flex flex-wrap items-center gap-2">
        {wide ? (
          <IconButton label={t("목록 펼치기", "Show list")} onClick={() => setLib("open")}>
            <PanelLeft size={15} />
          </IconButton>
        ) : (
          <ScopeSelect
            scope={scope}
            hasEntries={hasEntries}
            openProjectName={openProjectName}
            pastProjects={pastProjects}
            hasNoProject={view.hasNoProject}
            sellers={sellers}
            sellerLabel={sellerLabel}
            onPick={setScope}
          />
        )}
        {hasEntries && <PeriodPicker period={period} onPick={setPeriod} />}
      </div>
    ) : null;

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {showLib && (
        <HistoryLibrary
          chainId={chain.id}
          scope={scope}
          period={period}
          view={view}
          loading={entries === null}
          plus={plus}
          openProjectName={openProjectName}
          project={project}
          locked={locked}
          pastProjects={pastProjects}
          trusted={trusted}
          sellerLabel={sellerLabel}
          onPickScope={setScope}
          onPickPeriod={setPeriod}
          onCollapse={() => setLib("closed")}
        />
      )}

      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-[calc(var(--window-top)-4px)] pb-12">
        <div className="max-w-[840px]">
          {scopeSwitcher}

          {activeSeller ? (
            <>
              <SellerDetail
                seller={activeSeller}
                allowedPayTos={allowedPayTosFor(activeSeller, trusted, chain.id)}
                periodOn={period !== "all"}
                partial={scopePartial}
                onMore={scopeMore}
              />
              {error && <HistoryErrorBar error={error} onRetry={onRetry} />}
            </>
          ) : (
            <>
              {scope === "all" || scopeSeller !== null ? (
                <PageTitle
                  title={t("거래 내역", "History")}
                  sub={
                    <span className="num">
                      {entries === null
                        ? t("불러오는 중…", "Loading…")
                        : t(`오늘 출금·정산 ${partial ? `${todayCount}+` : todayCount}건`, `Today: ${partial ? `${todayCount}+` : todayCount} paid`)}
                    </span>
                  }
                  aside={exportButton}
                />
              ) : scope === "vault" ? (
                <PageTitle
                  title={t("온체인 금고", "On-chain vault")}
                  sub={
                    <span className="num">
                      {entries === null
                        ? t("불러오는 중…", "Loading…")
                        : t(`${view.vault.length}${plus}건`, `${view.vault.length}${plus} transactions`)}
                    </span>
                  }
                />
              ) : scope === "general" ? (
                <PageTitle
                  title={t("일반 거래", "Regular transactions")}
                  sub={
                    <span className="num">
                      {entries === null
                        ? t("불러오는 중…", "Loading…")
                        : t(
                            `${view.general.length}${plus}건 · 정산 ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC`,
                            `${view.general.length}${plus} transactions · ${fmtUsdcSum(view.paidAllUsdc)}${plus} USDC settled`,
                          )}
                    </span>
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
                        {exportButton}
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
                  {exporting && canExport && <ExportPanel key="export" initialProject={scopeProject ?? ""} />}
                </AnimatePresence>
                <SavingsLine />
              </div>

              <div className="mt-6">
                <HistoryRecords
                  rows={visibleEntries}
                  hasEntries={hasEntries}
                  error={error}
                  onRetry={onRetry}
                  onMore={scopeMore}
                />
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
}
