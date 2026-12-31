// AI 연결 화면 — 기본 목록은 Antigravity · Claude Code · Codex 3종 + 기타 AI(직접 추가).
// 큰 창은 부두 2단 구조(왼쪽 228px 회색 목록 / 오른쪽 선택 AI 상세), 팝오버(420px)는 컴팩트 칩 목록을 쓴다.
// 등록된 사용자 지정 키(`custom-*`)는 목록에 함께 표시해 관리·회수할 수 있게 한다.

import { useCallback, useEffect, useMemo, useState } from "react";
import { motion } from "framer-motion";
import { Plug } from "lucide-react";
import { cn } from "@/lib/cn";
import {
  PRIMARY_AGENT_IDS,
  type AgentId,
  type AgentUsage,
  type AgentView,
  type SpendHealth,
} from "@/lib/agentTypes";
import {
  agentName,
  agentState,
  FALLBACK_MCP_PATH,
  hasActiveMandate,
  isLegacyAgent,
  isOfficialAgent,
  registration,
  type AgentState,
} from "@/lib/agents";
import type { ConnectStatus, HistoryEntry } from "@/lib/types";
import { usePoll } from "@/lib/usePoll";
import { enter } from "@/components/ui";
import { HelpHintBox, HelpHintButton } from "@/components/HelpHint";
import { SubPageShell } from "@/components/WindowShell";
import { Eyebrow, PageTitle, Selectable, Skel, useDelayed, useWidth } from "@/components/win";
import { t } from "@/lib/i18n";
import { ConnectFlowDiagram } from "@/lib/helpVault";
import { isWindow } from "@/lib/win";
import { AgentDetail } from "@/screens/connect/AgentDetail";
import { AgentList } from "@/screens/connect/AgentList";
import { OtherClientsCard } from "@/screens/connect/ClientCards";
import { StaleInstallNote } from "@/screens/connect/ConnectPrimitives";
import { CustomAgentPanel } from "@/screens/connect/CustomAgentPanel";
import { LedgerRepair } from "@/screens/connect/LedgerRepair";
import { LegacyKeyCleanup } from "@/screens/connect/LegacyKeyCleanup";
import { OtherApps } from "@/screens/connect/OtherApps";
import { useConnectRunners } from "@/screens/connect/useConnectRunner";

type Pick = AgentId | "other";
type DotTone = "live" | "set" | "bad" | "off";

function dotOf(state: AgentState | null): DotTone {
  if (state === "live") return "live";
  if (state === "set") return "set";
  if (state === "stale" || state === "keyless") return "bad";
  return "off";
}

function metaOf(state: AgentState | null, view: AgentView | null): string {
  if (state === "stale" || state === "keyless") return t("다시 등록 필요", "Re-register");
  if (state === "live" || state === "set") {
    const base = state === "live" ? t("사용 중", "In use") : t("연결됨", "Connected");
    return hasActiveMandate(view) ? t(`${base} · AI 예산`, `${base} · budget`) : base;
  }
  return t("꺼짐", "Off");
}

function AgentNavRow({
  on,
  onPick,
  name,
  meta,
  dot,
}: {
  on: boolean;
  onPick: () => void;
  name: string;
  meta: React.ReactNode;
  dot: DotTone;
}) {
  return (
    <li>
      <Selectable on={on} onClick={onPick} className="px-3 py-2">
        <span className="flex items-center gap-2 min-w-0">
          <span
            aria-hidden
            className={cn(
              "w-1.5 h-1.5 shrink-0 rounded-full",
              dot === "live" && "bg-ok ring-[3px] ring-ok-tint",
              dot === "set" && "bg-ok",
              dot === "bad" && "bg-danger",
              dot === "off" && "bg-ink-300",
            )}
          />
          <span className={cn("truncate text-md", on ? "text-ink-900 font-semibold" : "text-ink-700")}>{name}</span>
        </span>
        <span className="mt-0.5 block pl-3.5 text-sm truncate text-ink-500">{meta}</span>
      </Selectable>
    </li>
  );
}

export function ConnectScreen({
  entries,
  onClose,
  onOpenHelp,
}: {
  entries?: HistoryEntry[] | null;
  onClose: () => void;
  onOpenHelp?: () => void;
}) {
  const connect = usePoll<ConnectStatus>("get_connect_status");
  const agents = usePoll<AgentView[]>("get_agents");
  const usage = usePoll<AgentUsage[]>("get_agent_usage");
  const health = usePoll<SpendHealth>("agent_spend_health");
  const status = connect.data;

  const refreshAll = useCallback(() => {
    connect.refresh();
    agents.refresh();
    usage.refresh();
    health.refresh();
  }, [connect.refresh, agents.refresh, usage.refresh, health.refresh]);
  const runner = useConnectRunners(refreshAll);

  // 등록 상태가 바뀌면 키 목록도 바로 다시 읽어 막 등록한 AI가 «키 없음» 으로 머물지 않게 한다.
  const regSig = status
    ? PRIMARY_AGENT_IDS.map((id) => Object.values(registration(status, id)).join()).join("|")
    : "";
  useEffect(() => {
    if (regSig) agents.refresh();
  }, [regSig, agents.refresh]);

  // 기본 3종(Antigravity · Claude Code · Codex) + 등록된 사용자 지정 AI(`custom-*`)만 노출한다.
  // 레거시 공식 ID(claude-desktop · cursor)는 로컬 흔적이 남아 있어도 UI 목록에서 제외하며,
  // 봉인된 agents.json에 실제 등록된 키가 있을 때만 하단 1회 정리 경로를 조건부 노출한다.
  const ids = useMemo<AgentId[]>(() => {
    const custom = (agents.data ?? [])
      .filter((a) => !isOfficialAgent(a.id) && a.registered)
      .map((a) => a.id);
    return [...PRIMARY_AGENT_IDS, ...custom];
  }, [agents.data]);

  const legacyAgents = useMemo<AgentView[]>(
    () => (agents.data ?? []).filter((a) => isLegacyAgent(a.id) && a.registered),
    [agents.data],
  );

  const view = (id: AgentId) => agents.data?.find((a) => a.id === id) ?? null;
  const registeredCount = useMemo(
    () => (agents.data ?? []).filter((a) => a.registered).length,
    [agents.data],
  );
  const states = useMemo(() => {
    // 키 목록을 못 읽었어도 등록은 할 수 있게 한다(오류는 위에 따로 보인다).
    if (!status || (!agents.data && !agents.error)) return null;
    const out: Record<AgentId, AgentState> = {};
    for (const id of ids) {
      out[id] = agentState(registration(status, id), agents.data?.find((a) => a.id === id) ?? null, id);
    }
    return out;
  }, [status, agents.data, agents.error, ids]);

  const [pick, setPick] = useState<Pick | null>(null);
  const [repairNotice, setRepairNotice] = useState<string | null>(null);
  const validPick: Pick | null = pick === "other" || (pick && ids.includes(pick)) ? pick : null;
  const defaultAgent: AgentId =
    PRIMARY_AGENT_IDS.find((id) => registration(status, id).on) ??
    PRIMARY_AGENT_IDS.find((id) => registration(status, id).tool) ??
    PRIMARY_AGENT_IDS[0];
  const chosen: Pick = validPick ?? defaultAgent;

  const mcpPath = status?.mcp_path ?? FALLBACK_MCP_PATH;
  const tempNoPath = !!status?.temp_location && !status.mcp_path;
  const staleInstall = status?.installed_version_mismatch ?? null;

  const alerts = (
    <>
      {staleInstall && status && <StaleInstallNote installed={staleInstall} running={status.app_version} />}
      {health.data && health.data !== "ok" && (
        <LedgerRepair health={health.data} onChanged={refreshAll} onNotice={setRepairNotice} />
      )}
      {repairNotice && (
        <section role="status" className="flex items-start justify-between gap-3 px-5 py-4 rounded-[var(--radius-card)] bg-surface">
          <p className="text-sm leading-relaxed text-ink-700">{repairNotice}</p>
          <button type="button" onClick={() => setRepairNotice(null)} className="shrink-0 text-sm text-ink-500 hover:text-ink-900">
            {t("닫기", "Dismiss")}
          </button>
        </section>
      )}
      {agents.error && (
        <p role="alert" className="text-sm text-danger break-words">
          {t("AI 키 상태를 읽지 못했습니다. ", "Couldn't read AI key status. ")}
          {agents.error}
        </p>
      )}
    </>
  );

  if (isWindow) {
    return (
      <WindowConnectBoard
        ids={ids} legacyAgents={legacyAgents} chosen={chosen} onPick={setPick}
        status={status} states={states} view={view} usage={usage.data} entries={entries}
        mcpPath={mcpPath} tempNoPath={tempNoPath} registeredCount={registeredCount}
        runner={runner} alerts={alerts} onChanged={refreshAll} onOpenHelp={onOpenHelp}
      />
    );
  }

  const popoverAgent: AgentId = chosen === "other" ? defaultAgent : chosen;
  return (
    <SubPageShell icon={<Plug size={13} />} title={t("AI 연결", "Connect an AI")} onClose={onClose}>
      <motion.div {...enter} className="w-full flex flex-col gap-5">
        {alerts}
        <AgentList ids={ids} pick={popoverAgent} onPick={setPick} states={states} compact />
        <AgentDetail
          key={popoverAgent}
          id={popoverAgent}
          state={states?.[popoverAgent] ?? null}
          reg={registration(status, popoverAgent)}
          view={view(popoverAgent)}
          usage={usage.data}
          mcpPath={mcpPath}
          tempNoPath={tempNoPath}
          runner={runner(popoverAgent)}
          onChanged={refreshAll}
        />
        <OtherApps
          mcpPath={mcpPath}
          tempNoPath={tempNoPath}
          existingIds={ids}
          registeredCount={registeredCount}
          onCreated={(id) => {
            setPick(id);
            refreshAll();
          }}
        />
        {legacyAgents.length > 0 && <LegacyKeyCleanup agents={legacyAgents} onChanged={refreshAll} />}
      </motion.div>
    </SubPageShell>
  );
}

function WindowConnectBoard({
  ids, legacyAgents, chosen, onPick, status, states, view, usage, entries,
  mcpPath, tempNoPath, registeredCount, runner, alerts, onChanged, onOpenHelp,
}: {
  ids: AgentId[];
  legacyAgents: AgentView[];
  chosen: Pick;
  onPick: (p: Pick) => void;
  status: ConnectStatus | null;
  states: Record<AgentId, AgentState> | null;
  view: (id: AgentId) => AgentView | null;
  usage: AgentUsage[] | null;
  entries?: HistoryEntry[] | null;
  mcpPath: string;
  tempNoPath: boolean;
  registeredCount: number;
  runner: (id: AgentId) => ReturnType<ReturnType<typeof useConnectRunners>>;
  alerts: React.ReactNode;
  onChanged: () => void;
  onOpenHelp?: () => void;
}) {
  const [pageRef, pageW] = useWidth<HTMLDivElement>();
  const [hintOpen, setHintOpen] = useState(false);
  const wide = pageW >= 690;
  const loading = states === null;
  const late = useDelayed(loading, 150);

  return (
    <div ref={pageRef} className="flex h-full min-h-0 min-w-0 flex-1 bg-bg">
      {wide && (
        <nav
          aria-label={t("AI 목록", "AI list")}
          className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-[calc(var(--window-top)-4px)] pb-6 flex flex-col"
        >
          <div className="px-3 mb-1.5 flex items-center justify-between gap-2">
            <Eyebrow>{t("AI 연결", "Connect AI")}</Eyebrow>
            <HelpHintButton
              open={hintOpen}
              onToggle={() => setHintOpen((v) => !v)}
              label={t("AI 연결 설명 보기", "About Connect AI")}
            />
          </div>
          <ul className="flex flex-col gap-0.5">
            {ids.map((id) => {
              const s = states?.[id] ?? null;
              return (
                <AgentNavRow
                  key={id}
                  on={chosen === id}
                  onPick={() => onPick(id)}
                  name={agentName(id)}
                  meta={loading ? (late ? <Skel className="mt-1.5 h-3 w-14" /> : "\u00a0") : metaOf(s, view(id))}
                  dot={loading ? "off" : dotOf(s)}
                />
              );
            })}
            <AgentNavRow
              on={chosen === "other"}
              onPick={() => onPick("other")}
              name={t("기타 AI", "Other AIs")}
              meta={t("직접 추가", "Add manually")}
              dot="off"
            />
          </ul>
        </nav>
      )}

      <section className="flex-1 min-w-0 h-full overflow-y-auto bg-bg px-6 min-[1100px]:px-10 pt-[calc(var(--window-top)-4px)] pb-12">
        <div className="max-w-[760px]">
          {!wide && (
            <div className="mb-6 flex items-center gap-2">
              <select
                value={chosen}
                onChange={(e) => onPick(e.target.value as Pick)}
                aria-label="AI"
                className="h-9 max-w-full rounded-[var(--radius-pill)] px-3.5 text-md bg-surface text-ink-900 outline-none focus:ring-2 focus:ring-ok/40"
              >
                {ids.map((id) => (
                  <option key={id} value={id}>{agentName(id)}</option>
                ))}
                <option value="other">{t("기타 AI (직접 추가)", "Other AIs (manual)")}</option>
              </select>
              <HelpHintButton
                open={hintOpen}
                onToggle={() => setHintOpen((v) => !v)}
                label={t("AI 연결 설명 보기", "About Connect AI")}
              />
            </div>
          )}

          <HelpHintBox open={hintOpen} onClose={() => setHintOpen(false)} onOpenHelp={onOpenHelp} className="mb-6">
            <ConnectFlowDiagram compact />
            <p>
              {t(
                "AI 앱에 Kura를 한 번 등록(MCP)해 두면, 결제가 필요할 때 이 지갑에 승인을 요청합니다. 개인키는 Kura 밖으로 나가지 않습니다.",
                "Register Kura once via MCP so AI apps can request payments here. Your private keys never leave Kura.",
              )}
            </p>
          </HelpHintBox>
          <div className="flex flex-col gap-5 mb-6 empty:hidden">{alerts}</div>

          {chosen === "other" ? (
            <div>
              <Eyebrow className="mb-1">{t("AI 연결", "Connect AI")}</Eyebrow>
              <PageTitle
                title={t("기타 AI", "Other AIs")}
                sub={t(
                  "다른 MCP 앱이나 자체 스크립트도 전용 키를 만들거나 서버 경로를 직접 등록해 연결할 수 있습니다.",
                  "Connect other MCP apps or scripts by creating a dedicated key or registering the server path manually.",
                )}
              />
              <div className="mt-8 space-y-10">
                <CustomAgentPanel
                  mcpPath={mcpPath}
                  tempNoPath={tempNoPath}
                  existingIds={ids}
                  registeredCount={registeredCount}
                  onCreated={(id) => {
                    onPick(id);
                    onChanged();
                  }}
                />
                <OtherClientsCard tempNoPath={tempNoPath} mcpPath={mcpPath} />
              </div>
            </div>
          ) : (
            <AgentDetail
              key={chosen}
              id={chosen}
              state={states?.[chosen] ?? null}
              reg={registration(status, chosen)}
              view={view(chosen)}
              usage={usage}
              entries={entries}
              mcpPath={mcpPath}
              tempNoPath={tempNoPath}
              runner={runner(chosen)}
              onChanged={onChanged}
            />
          )}

          {legacyAgents.length > 0 && (
            <div className="mt-10">
              <LegacyKeyCleanup agents={legacyAgents} onChanged={onChanged} />
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
