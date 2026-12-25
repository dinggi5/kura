// 거래 내역 화면 — 큰 창은 스위스 그리드 4열 좌측 축 정렬 + 인라인 상세 펼침(+ 접기 패널에 프로젝트·거래한 판매자),
// 팝오버(420px)는 기존 컴팩트 카드 목록을 유지한다.

import { AnimatePresence } from "framer-motion";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Download, Loader2, PanelLeft } from "lucide-react";
import { useAddressBook } from "@/lib/addressBook";
import type { ProjectView } from "@/lib/agentTypes";
import { useChain } from "@/lib/chain";
import { fmtExact, shortenAddress } from "@/lib/format";
import {
  fmtUsdcSum,
  groupByProject,
  paidTodayCount,
  remainingRatio,
  remainingUsdc,
  type HistoryScope,
} from "@/lib/historyGroups";
import { allowedPayTosFor, sellersOf } from "@/lib/services";
import { useSync } from "@/lib/sync";
import type { HistoryEntry, TrustedAddrs } from "@/lib/types";
import {
  Empty,
  Eyebrow,
  Gauge,
  GhostButton,
  IconButton,
  Loading,
  PageTitle,
  usePref,
  useWidth,
} from "@/components/win";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useSealContext } from "@/screens/wallet/useSeal";
import { SavingsLine } from "@/screens/history/HistoryExtras";
import { ExportPanel } from "@/screens/history/ExportPanel";
import { HistoryLibrary } from "@/screens/history/HistoryLibrary";
import { HistoryList } from "@/screens/history/HistoryList";
import { PopoverHistory } from "@/screens/history/PopoverHistory";
import { SellerDetail } from "@/screens/history/SellerDetail";

type ViewScope = HistoryScope | `seller:${string}`;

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
  // 거래 내역 왼쪽 패널(프로젝트·거래한 판매자)은 기본적으로 닫아 두고 필요할 때 펼쳐 본다.
  const [lib, setLib] = usePref<"open" | "closed">("history.panel", "closed");
  const [scope, setScope] = useState<ViewScope>("all");
  const [exporting, setExporting] = useState(false);
  const [trusted, setTrusted] = useState<TrustedAddrs | null>(null);
  const trustedSeq = useRef(0);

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

  useSync(loadTrusted);
  useEffect(() => {
    const off = listen<number>("history-changed", loadTrusted);
    return () => {
      void off.then((stop) => stop());
    };
  }, [loadTrusted]);

  const grouped = useMemo(
    () => (entries ? groupByProject(entries) : { projects: [], noProject: [], paidAllUsdc: 0n, paidNoProjectUsdc: 0n }),
    [entries],
  );
  const sellers = useMemo(() => (entries ? sellersOf(entries) : []), [entries]);
  const openProjectName = project?.project.trim() || null;
  const pastProjects = useMemo(
    () => grouped.projects.filter((g) => g.project !== openProjectName),
    [grouped.projects, openProjectName],
  );
  const hasProjects = Boolean(openProjectName || grouped.projects.length > 0);
  const hasSidebar = hasProjects || sellers.length > 0;
  const showLib = hasSidebar && wide && lib === "open";

  const scopeProject = scope.startsWith("project:") ? scope.slice(8) : null;
  const scopeSeller = scope.startsWith("seller:") ? scope.slice(7) : null;
  const activeSeller = scopeSeller ? sellers.find((s) => s.key === scopeSeller) ?? null : null;

  const scopeLost =
    entries !== null &&
    ((scopeProject !== null && scopeProject !== openProjectName && !grouped.projects.some((g) => g.project === scopeProject)) ||
      (scope === "nojob" && (!hasProjects || grouped.noProject.length === 0)) ||
      (scopeSeller !== null && !sellers.some((s) => s.key === scopeSeller)));

  useEffect(() => {
    if (scopeLost) setScope("all");
  }, [scopeLost]);

  useEffect(() => {
    if (scope === "nojob" || scopeSeller !== null) setExporting(false);
  }, [scope, scopeSeller]);

  const plus = partial ? "+" : "";

  const visibleEntries = useMemo(() => {
    if (entries === null) return null;
    if (scope === "all") return [...entries].sort((a, b) => b.ts - a.ts);
    if (scope === "nojob") return grouped.noProject;
    if (scopeProject !== null) return grouped.projects.find((g) => g.project === scopeProject)?.rows ?? [];
    return [];
  }, [entries, scope, scopeProject, grouped]);

  const sellerLabel = (s: (typeof sellers)[number]) =>
    s.host || (s.payTos[0] ? nameOf(s.payTos[0]) : null) || shortenAddress(s.key);

  const todayCount = paidTodayCount(entries);
  const activeGroup = scopeProject ? grouped.projects.find((g) => g.project === scopeProject) ?? null : null;
  const isOpenScope = Boolean(scopeProject && scopeProject === openProjectName && project);

  const scopeSwitcher =
    hasSidebar && wide && lib === "closed" ? (
      <div className="mb-6 flex items-center">
        <IconButton label={t("목록 펼치기", "Show list")} onClick={() => setLib("open")}>
          <PanelLeft size={15} />
        </IconButton>
      </div>
    ) : hasSidebar && !wide ? (
      <div className="mb-6 flex items-center gap-2">
        <select
          value={scope}
          onChange={(e) => setScope(e.target.value as ViewScope)}
          aria-label={t("거래 내역 보기 범위", "Transaction view scope")}
          className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
        >
          <option value="all">{t("전체 거래 내역", "All transactions")}</option>
          {openProjectName && <option value={`project:${openProjectName}`}>{openProjectName}</option>}
          {pastProjects.map((g) => (
            <option key={g.project} value={`project:${g.project}`}>
              {g.project}
            </option>
          ))}
          {hasProjects && grouped.noProject.length > 0 && (
            <option value="nojob">{t("미분류", "Uncategorized")}</option>
          )}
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
    ) : null;

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {showLib && (
        <HistoryLibrary
          chainId={chain.id}
          scope={scope}
          entriesCount={entries ? entries.length : null}
          plus={plus}
          paidAllUsdc={grouped.paidAllUsdc}
          openProjectName={openProjectName}
          project={project}
          locked={locked}
          pastProjects={pastProjects}
          noProjectCount={grouped.noProject.length}
          paidNoProjectUsdc={grouped.paidNoProjectUsdc}
          sellers={sellers}
          trusted={trusted}
          sellerLabel={sellerLabel}
          onPickScope={(next) => setScope(next as ViewScope)}
          onCollapse={() => setLib("closed")}
        />
      )}

      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-14 pb-12">
        <div className="max-w-[840px]">
          {scopeSwitcher}

          {activeSeller ? (
            <SellerDetail
              seller={activeSeller}
              allowedPayTos={allowedPayTosFor(activeSeller, trusted, chain.id)}
              partial={partial}
              onMore={onMore}
            />
          ) : (
            <>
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
            </>
          )}
        </div>
      </section>
    </div>
  );
}
