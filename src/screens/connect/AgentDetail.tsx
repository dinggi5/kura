// AI 연결 화면 오른쪽 상세 — 상태 한 줄, 원클릭 등록, 직접 등록, AI 예산, 키 회수.

import { Check, Copy, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId, AgentUsage, AgentView } from "@/lib/agentTypes";
import { AGENT_NAME, stateLabel, type AgentState, type Registration } from "@/lib/agents";
import { useCopy } from "@/lib/useCopy";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { CodeBox, StateTag } from "./ConnectPrimitives";
import { ManualRegister } from "./ManualRegister";
import { MandatePanel } from "./MandatePanel";
import { RevokeKey } from "./RevokeKey";
import type { Runner } from "./useConnectRunner";

const quietBtn = isWindow ? cn(secondaryBtn, "w-full") : cn(secondaryBtn, "w-full bg-bg border border-line");

function summary(id: AgentId, state: AgentState, reg: Registration, view: AgentView | null): string {
  if (state === "stale") {
    return t("옛 설치 경로를 가리키고 있습니다. 다시 등록하면 이 앱으로 바로잡습니다.",
      "It points at an older install. Register again to point it at this app.");
  }
  if (state === "keyless") {
    return view?.alive && !view.keyed && reg.keyed
      ? t("실행 중인 AI가 키를 읽지 못했습니다. AI를 다시 시작하십시오.", "The running AI couldn't read its key. Restart the AI.")
      : t("키 없이 등록된 연결입니다. 다시 등록하면 이 AI만의 키가 생깁니다.",
        "It's registered without a key. Register again to give this AI a key of its own.");
  }
  if (state === "live" || state === "set") {
    return t("이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.", "Only requests signed with this AI's key count as its payments.");
  }
  if (!reg.tool) {
    return id === "antigravity"
      ? t("이 맥에서 Antigravity를 찾지 못했습니다. 직접 등록할 수도 있습니다.", "Antigravity isn't on this Mac. You can still register it yourself.")
      : t(`${id === "codex" ? "codex" : "claude"} 명령을 찾지 못했습니다. 직접 등록할 수도 있습니다.`,
        `Couldn't find the ${id === "codex" ? "codex" : "claude"} command. You can still register it yourself.`);
  }
  return t("한 번 누르면 등록하고 이 AI만의 키를 만듭니다.", "One press registers it and gives this AI a key of its own.");
}

export function AgentDetail({
  id,
  state,
  reg,
  view,
  usage,
  mcpPath,
  tempNoPath,
  runner,
  onChanged,
}: {
  id: AgentId;
  state: AgentState | null;
  reg: Registration;
  view: AgentView | null;
  usage: AgentUsage[] | null;
  mcpPath: string;
  tempNoPath: boolean;
  runner: Runner;
  onChanged: () => void;
}) {
  const [restoreCopied, copyRestore] = useCopy();
  const restore = runner.error?.restore_command ?? null;
  const registered = reg.on || reg.other;

  return (
    <div className="min-w-0 space-y-8">
      <section className="space-y-3">
        <div className="flex items-center justify-between gap-3">
          <h2 className="text-lg font-semibold tracking-tight text-ink-900">{AGENT_NAME[id]}</h2>
          {state && <StateTag ok={state === "live" || state === "set"} label={stateLabel(state)} />}
        </div>
        <p className="text-sm leading-relaxed text-ink-500">
          {state ? summary(id, state, reg, view) : "\u00a0"}
        </p>
        {tempNoPath ? (
          <p className="text-sm leading-relaxed text-ink-500">
            {t("Kura를 응용 프로그램 폴더로 옮겨서 연 뒤 연결하십시오.", "Move Kura to Applications and open it from there, then connect.")}
          </p>
        ) : (
          state && reg.tool && (
            <button
              type="button"
              onClick={runner.connect}
              disabled={runner.busy}
              className={state === "live" || state === "set" ? quietBtn : cn(primaryBtn, "w-full")}
            >
              {runner.busy ? <Loader2 size={15} className="animate-spin" /> : registered ? t("다시 등록", "Register again") : t("연결", "Connect")}
            </button>
          )
        )}
        {runner.error && (
          <div role="alert" className="space-y-2.5">
            <p className="text-sm leading-relaxed text-danger break-words">{runner.error.message}</p>
            {restore && (
              <>
                <p className="text-sm leading-relaxed text-ink-500">
                  {t("직접 등록이 또 실패하면 아래 명령으로 원래 등록을 되돌릴 수 있습니다.",
                    "If registering by hand fails too, this command puts the old entry back.")}
                </p>
                <CodeBox text={restore} />
                <button type="button" onClick={() => copyRestore(restore)} className={quietBtn}>
                  {restoreCopied ? <Check size={14} /> : <Copy size={14} />} {t("되돌리기 명령 복사", "Copy restore command")}
                </button>
              </>
            )}
          </div>
        )}
        {!tempNoPath && state && (!reg.tool || runner.error) && <ManualRegister id={id} mcpPath={mcpPath} />}
      </section>

      {view?.registered && <MandatePanel id={id} view={view} usage={usage} onChanged={onChanged} />}
      {view?.registered && <RevokeKey id={id} onChanged={onChanged} />}
    </div>
  );
}
