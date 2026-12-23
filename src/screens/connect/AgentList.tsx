// AI 연결 화면 목록 — 점 하나로 상태를 말한다. 넓은 창은 세로 목록, 좁은 화면(420px 팝오버)은 줄바꿈 칩.

import { cn } from "@/lib/cn";
import type { AgentId } from "@/lib/agentTypes";
import { agentName, isOfficialAgent, stateLabel, type AgentState } from "@/lib/agents";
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
  ids,
  pick,
  onPick,
  states,
  compact,
}: {
  ids: AgentId[];
  pick: AgentId;
  onPick: (id: AgentId) => void;
  /** 아직 못 읽었으면 null — «꺼짐» 이라고 단정하지 않는다. */
  states: Record<AgentId, AgentState> | null;
  compact: boolean;
}) {
  if (compact) {
    return (
      <div
        role="tablist"
        aria-label={t("AI", "AI")}
        className="flex flex-wrap gap-1 p-1.5 rounded-[var(--radius-card)] bg-surface"
      >
        {ids.map((id) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={pick === id}
            onClick={() => onPick(id)}
            className={cn(
              "h-8 max-w-full inline-flex items-center gap-1.5 px-2.5",
              "rounded-[var(--radius-pill)] text-sm tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              pick === id ? "bg-bg text-ink-900 font-medium" : "text-ink-500 hover:text-ink-900",
            )}
          >
            <Dot state={states?.[id] ?? null} />
            <span className="truncate">{agentName(id)}</span>
          </button>
        ))}
      </div>
    );
  }

  const official = ids.filter((id) => isOfficialAgent(id));
  const custom = ids.filter((id) => !isOfficialAgent(id));
  const renderItem = (id: AgentId) => (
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
            {agentName(id)}
          </span>
        </span>
        <span className="block pl-3.5 mt-0.5 text-sm text-ink-500 truncate">
          {states ? stateLabel(states[id]) : "\u00a0"}
        </span>
      </button>
    </li>
  );

  return (
    <div role="tablist" aria-label={t("AI", "AI")} className="flex flex-col gap-1">
      <ul className="flex flex-col gap-1">{official.map(renderItem)}</ul>
      {custom.length > 0 && (
        <div className="mt-3 flex flex-col gap-1">
          <p className="px-3 mb-0.5 text-sm text-ink-300">{t("사용자 지정", "Custom")}</p>
          <ul className="flex flex-col gap-1">{custom.map(renderItem)}</ul>
        </div>
      )}
    </div>
  );
}
