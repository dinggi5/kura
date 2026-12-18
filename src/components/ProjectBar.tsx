// 열린 프로젝트 예산 한 줄 — 이름 · 쓴 금액 / 예산 · 끝내기. 끝내면 같은 프로젝트의 다음 결제는 다시 승인 창으로 간다.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Briefcase, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ProjectView } from "@/lib/agentTypes";
import { agentName } from "@/lib/agents";
import { fmtExact } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { enter } from "@/components/ui";
import { t } from "@/lib/i18n";

export function ProjectBar({ chainId }: { chainId: number }) {
  const { data, refresh } = usePoll<ProjectView | null>("project_status");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  if (!data || data.chain_id !== chainId) return null;

  async function end() {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await invoke("end_project");
    } catch (e) {
      setError(String(e));
    } finally {
      running.current = false;
      setBusy(false);
      refresh();
    }
  }

  return (
    <motion.div {...enter} className="w-full px-4 py-3 rounded-[var(--radius-card)] bg-surface">
      <div className="flex items-center gap-3">
        <Briefcase size={16} className="shrink-0 text-ok" />
        <div className="flex-1 min-w-0">
          <p className="text-sm font-medium leading-snug tracking-tight text-ink-900 truncate" title={data.project}>
            {data.project}
          </p>
          <p className="mt-0.5 text-sm text-ink-500 truncate">
            <span className="num">{fmtExact(data.spent)} / {fmtExact(data.budget)}</span> USDC
            {data.agent && ` · ${agentName(data.agent)}`}
          </p>
        </div>
        <button
          type="button"
          onClick={() => void end()}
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
