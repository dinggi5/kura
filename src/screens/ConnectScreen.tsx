// AI 연결 화면 — 공식 5종(Antigravity · Claude Code · Codex · Claude 데스크톱 · Cursor)과 사용자 지정 AI를 키로 연결하고 AI 예산을 본다.
// 감지는 전부 로컬 파일 읽기라 3초 폴링으로 터미널·확장 설치를 마치고 돌아와도 화면이 따라잡는다.

import { useCallback, useEffect, useMemo, useState } from "react";
import { motion } from "framer-motion";
import { Plug } from "lucide-react";
import { cn } from "@/lib/cn";
import { OFFICIAL_AGENT_IDS, type AgentId, type AgentUsage, type AgentView, type SpendHealth } from "@/lib/agentTypes";
import { agentState, FALLBACK_MCP_PATH, isOfficialAgent, registration, type AgentState } from "@/lib/agents";
import type { ConnectStatus } from "@/lib/types";
import { usePoll } from "@/lib/usePoll";
import { enter } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { t } from "@/lib/i18n";
import { isWindow, useWide } from "@/lib/win";
import { AgentDetail } from "@/screens/connect/AgentDetail";
import { AgentList } from "@/screens/connect/AgentList";
import { LedgerRepair } from "@/screens/connect/LedgerRepair";
import { StaleInstallNote } from "@/screens/connect/ConnectPrimitives";
import { OtherApps } from "@/screens/connect/OtherApps";
import { useConnectRunners } from "@/screens/connect/useConnectRunner";

export function ConnectScreen({ onClose }: { onClose: () => void }) {
  const wide = useWide() && isWindow;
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
    ? OFFICIAL_AGENT_IDS.map((id) => Object.values(registration(status, id)).join()).join("|")
    : "";
  useEffect(() => {
    if (regSig) agents.refresh();
  }, [regSig, agents.refresh]);

  const ids = useMemo<AgentId[]>(() => {
    const custom = (agents.data ?? [])
      .filter((a) => !isOfficialAgent(a.id) && a.registered)
      .map((a) => a.id);
    return [...OFFICIAL_AGENT_IDS, ...custom];
  }, [agents.data]);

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

  // 처음엔 이미 등록됐거나 이 맥에 있는 첫 AI를 고른다. 회수된 커스텀 ID는 기본 선택으로 돌린다.
  const [pick, setPick] = useState<AgentId | null>(null);
  const [repairNotice, setRepairNotice] = useState<string | null>(null);
  const validPick = pick && ids.includes(pick) ? pick : null;
  const chosen: AgentId =
    validPick ??
    OFFICIAL_AGENT_IDS.find((id) => registration(status, id).on) ??
    OFFICIAL_AGENT_IDS.find((id) => registration(status, id).tool) ??
    OFFICIAL_AGENT_IDS[0];

  const mcpPath = status?.mcp_path ?? FALLBACK_MCP_PATH;
  const tempNoPath = !!status?.temp_location && !status.mcp_path;
  const staleInstall = status?.installed_version_mismatch ?? null;

  const detail = (
    <AgentDetail
      key={chosen}
      id={chosen}
      state={states?.[chosen] ?? null}
      reg={registration(status, chosen)}
      view={view(chosen)}
      usage={usage.data}
      mcpPath={mcpPath}
      tempNoPath={tempNoPath}
      runner={runner(chosen)}
      onChanged={refreshAll}
    />
  );

  return (
    <SubPageShell icon={<Plug size={isWindow ? 18 : 13} />} title={t("AI 연결", "Connect an AI")} onClose={isWindow ? undefined : onClose} wide={wide}>
      <motion.div {...enter} className={cn("w-full flex flex-col", isWindow ? "gap-10" : "gap-5")}>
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
        {wide ? (
          <div className="grid grid-cols-[180px_minmax(0,1fr)] gap-10">
            <AgentList ids={ids} pick={chosen} onPick={setPick} states={states} compact={false} />
            {detail}
          </div>
        ) : (
          <>
            <AgentList ids={ids} pick={chosen} onPick={setPick} states={states} compact />
            {detail}
          </>
        )}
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
      </motion.div>
    </SubPageShell>
  );
}
