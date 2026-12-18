// AI 연결 화면 목록 — 점 하나로 상태를 말한다. 넓은 창은 세로 목록, 좁은 화면은 가로 칩.

import { cn } from "@/lib/cn";
import { AGENT_IDS, type AgentId } from "@/lib/agentTypes";
import { AGENT_NAME, stateLabel, type AgentState } from "@/lib/agents";
import { t } from "@/lib/i18n";

function Dot({ state }: { state: AgentState | null }) {
  return (
    <span
      aria-hidden
      className={cn(
        "inline-block w-1.5 h-1.5 shrink-0 rounded-full",
        state === "live" && "bg-ok ring-[3px] ring-ok-tint",
        state === "set" && "bg-ok",
        (state === "stale" || state === "keyless") && "bg-danger",
        (state === "off" || state === null) && "bg-ink-300",
      )}
    />
  );
}

export function AgentList({
  pick,
  onPick,
  states,
  compact,
}: {
  pick: AgentId;
  onPick: (id: AgentId) => void;
  /** 아직 못 읽었으면 null — «꺼짐» 이라고 단정하지 않는다. */
  states: Record<AgentId, AgentState> | null;
  compact: boolean;
}) {
  if (compact) {
    return (
      <div role="tablist" aria-label={t("AI", "AI")} className="flex gap-1 p-1 rounded-[var(--radius-pill)] bg-surface">
        {AGENT_IDS.map((id) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={pick === id}
            onClick={() => onPick(id)}
            className={cn(
              "flex-1 min-w-0 h-8 inline-flex items-center justify-center gap-1.5 px-2",
              "rounded-[var(--radius-pill)] text-sm tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              pick === id ? "bg-bg text-ink-900 font-medium" : "text-ink-500 hover:text-ink-900",
            )}
          >
            <Dot state={states?.[id] ?? null} />
            <span className="truncate">{AGENT_NAME[id]}</span>
          </button>
        ))}
      </div>
    );
  }
  return (
    <ul role="tablist" aria-label={t("AI", "AI")} className="flex flex-col gap-1">
      {AGENT_IDS.map((id) => (
        <li key={id}>
          <button
            type="button"
            role="tab"
            aria-selected={pick === id}
            onClick={() => onPick(id)}
            className={cn(
              "w-full text-left px-3 py-2.5 rounded-[var(--radius-control)]",
              "transition-colors duration-[var(--duration-base)]",
              pick === id ? "bg-surface" : "hover:bg-surface",
            )}
          >
            <span className="flex items-center gap-2 min-w-0">
              <Dot state={states?.[id] ?? null} />
              <span className={cn("truncate text-md tracking-tight", pick === id ? "font-medium text-ink-900" : "text-ink-700")}>
                {AGENT_NAME[id]}
              </span>
            </span>
            <span className="block pl-3.5 mt-0.5 text-sm text-ink-500 truncate">
              {states ? stateLabel(states[id]) : "\u00a0"}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}
