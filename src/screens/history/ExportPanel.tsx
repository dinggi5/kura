// 내역 내보내기 — 기간·프로젝트를 고르고 CSV 로 저장하거나 인쇄용 정산서를 연다.

import { invoke } from "@tauri-apps/api/core";
import { ChevronDown, FileSpreadsheet, FileText, Loader2 } from "lucide-react";
import { motion } from "framer-motion";
import { useCallback, useEffect, useState } from "react";
import { useChain } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { cardBase, enter, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { shortcutLabel } from "@/lib/platform";
import { useSync } from "@/lib/sync";
import { isWindow } from "@/lib/win";
import { Segmented } from "@/screens/settings/Rows";

type Period = "month" | "last" | "year" | "all";
type Kind = "csv" | "statement";

/** 지역 시각 기준 `[from, to)` 유닉스 초. 0 은 끝 없음이다. */
export function periodRange(p: Period, now = new Date()): { from: number; to: number } {
  const sec = (d: Date) => Math.floor(d.getTime() / 1000);
  const y = now.getFullYear();
  const m = now.getMonth();
  if (p === "month") return { from: sec(new Date(y, m, 1)), to: sec(new Date(y, m + 1, 1)) };
  if (p === "last") return { from: sec(new Date(y, m - 1, 1)), to: sec(new Date(y, m, 1)) };
  if (p === "year") return { from: sec(new Date(y, 0, 1)), to: sec(new Date(y + 1, 0, 1)) };
  return { from: 0, to: 0 };
}

export function ExportPanel({ initialProject = "" }: { initialProject?: string }) {
  const chain = useChain();
  const [period, setPeriod] = useState<Period>("month");
  const [project, setProject] = useState(initialProject);
  const [projects, setProjects] = useState<string[]>([]);
  const [busy, setBusy] = useState<Kind | null>(null);
  const [done, setDone] = useState<{ kind: Kind; path: string; rows: number; pending: number } | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadProjects = useCallback(() => {
    invoke<string[]>("get_export_projects").then(setProjects).catch(() => setProjects([]));
  }, []);

  useEffect(() => {
    setProject(initialProject);
    setDone(null);
  }, [initialProject]);

  useEffect(() => {
    setDone(null);
    setError(null);
    loadProjects();
  }, [chain.id, loadProjects]);

  useSync((reason) => {
    if (reason !== "sync") return;
    setDone(null);
    setError(null);
    loadProjects();
  });

  const projectOptions = project && !projects.includes(project) ? [project, ...projects] : projects;

  async function run(kind: Kind) {
    setBusy(kind);
    setError(null);
    setDone(null);
    try {
      const r = await invoke<{ path: string; rows: number; pending: number }>("export_history", {
        kind,
        ...periodRange(period),
        project: project || null,
      });
      setDone({ kind, ...r });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  return (
    <motion.section {...enter} className={cn(isWindow ? cn(cardBase, "px-5 py-5 mb-6") : "px-1 py-1")}>
      <div className="flex flex-wrap items-center gap-3">
        <Segmented
          value={period}
          onPick={(v) => {
            setPeriod(v as Period);
            setDone(null);
          }}
          options={[
            { value: "month", label: t("이번 달", "This month") },
            { value: "last", label: t("지난달", "Last month") },
            { value: "year", label: t("올해", "This year") },
            { value: "all", label: t("전체", "All") },
          ]}
        />
        {projectOptions.length > 0 && (
          <span className="relative inline-flex items-center">
            <select
              value={project}
              onChange={(e) => {
                setProject(e.target.value);
                setDone(null);
              }}
              aria-label={t("프로젝트", "Project")}
              className={cn(
                "appearance-none h-9 max-w-[14rem] truncate rounded-[var(--radius-pill)] pl-4 pr-9 text-sm text-ink-900 outline-none cursor-pointer hover:bg-surface-hover focus:ring-2 focus:ring-ok/40 transition-colors",
                isWindow ? "bg-bg" : "bg-surface",
              )}
            >
              <option value="">{t("모든 프로젝트", "All projects")}</option>
              {projectOptions.map((p) => (
                <option key={p} value={p}>
                  {p}
                </option>
              ))}
            </select>
            <ChevronDown size={14} aria-hidden className="pointer-events-none absolute right-3 text-ink-500" />
          </span>
        )}
      </div>

      <div className="mt-4 flex gap-2">
        <button type="button" disabled={busy != null} onClick={() => run("csv")} className={cn(secondaryBtn, "flex-1", isWindow && "bg-bg")}>
          {busy === "csv" ? <Loader2 size={15} className="animate-spin" /> : <FileSpreadsheet size={15} />}
          {t("CSV 저장", "Save CSV")}
        </button>
        <button type="button" disabled={busy != null} onClick={() => run("statement")} className={cn(secondaryBtn, "flex-1", isWindow && "bg-bg")}>
          {busy === "statement" ? <Loader2 size={15} className="animate-spin" /> : <FileText size={15} />}
          {t("정산서 열기", "Open statement")}
        </button>
      </div>

      {done ? (
        <p role="status" className="mt-3 text-sm text-ink-500">
          {done.kind === "csv"
            ? t(`${done.rows}건을 저장했습니다.`, `Saved ${done.rows} rows.`)
            : t(`${done.rows}건으로 정산서를 열었습니다. ${shortcutLabel("P")} 를 눌러 PDF 로 저장할 수 있습니다.`, `Opened a statement with ${done.rows} rows. Press ${shortcutLabel("P")} to save as PDF.`)}
          {done.pending > 0 &&
            t(
              ` 결과를 아직 모르는 ${done.pending}건은 빠졌습니다. 내역에서 확인하십시오.`,
              ` ${done.pending} item(s) with no final result yet were left out. Check them in History.`,
            )}
          <span className="block mt-0.5 font-mono break-all select-text">{done.path}</span>
        </p>
      ) : error ? (
        <p role="alert" className="mt-3 text-sm text-danger break-all">{error}</p>
      ) : (
        <p className="mt-3 text-sm text-ink-500">
          {t(
            "실제로 오간 받음 · 보냄 · 정산만 담습니다. 직접 등록한 토큰은 보낸 내역만 있고, 세금 계산은 하지 않습니다.",
            "Only money actually received, sent or settled is included. Tokens you added show sent amounts only. Tax isn't calculated.",
          )}
        </p>
      )}
    </motion.section>
  );
}
