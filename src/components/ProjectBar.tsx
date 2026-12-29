// 열린 프로젝트 예산 한 줄 — 이름 · 쓴 금액 / 예산 · 끝내기. 끝내면 같은 프로젝트의 다음 결제는 다시 승인 창으로 간다.

import { motion } from "framer-motion";
import { Briefcase, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ProjectView } from "@/lib/agentTypes";
import { agentName } from "@/lib/agents";
import { fmtExact } from "@/lib/format";
import { enter } from "@/components/ui";
import { t } from "@/lib/i18n";

export function ProjectBar({
  project,
  onEnd,
  busy,
  error,
}: {
  project: ProjectView | null;
  onEnd: () => void;
  busy: boolean;
  error: string | null;
}) {
  if (!project) return null;

  return (
    <motion.div {...enter} className="w-full px-4 py-3 rounded-[var(--radius-card)] bg-surface">
      <div className="flex items-center gap-3">
        <Briefcase size={16} className="shrink-0 text-ok" />
        <div className="flex-1 min-w-0">
          <p className="text-sm font-medium leading-snug tracking-tight text-ink-900 truncate" title={project.project}>
            {project.project}
          </p>
          <p className="mt-0.5 text-sm text-ink-500 truncate">
            <span className="num">{fmtExact(project.spent)} / {fmtExact(project.budget)}</span> USDC
            {project.agent && ` · ${agentName(project.agent)}`}
          </p>
        </div>
        <button
          type="button"
          onClick={onEnd}
          disabled={busy}
          className={cn(
            "shrink-0 h-8 px-3.5 inline-flex items-center gap-1.5 rounded-[var(--radius-pill)] text-sm font-medium tracking-tight",
            "bg-bg text-ink-700 hover:bg-surface-hover transition-colors duration-[var(--duration-base)] disabled:opacity-45",
          )}
        >
          {busy && <Loader2 size={12} className="animate-spin" />}
          {t("끝내기", "End")}
        </button>
      </div>
      {error && <p role="alert" className="mt-2 text-sm text-danger break-words">{error}</p>}
    </motion.div>
  );
}
