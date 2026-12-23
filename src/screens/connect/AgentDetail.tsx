// AI 연결 화면 오른쪽 상세 — 상태 한 줄, 원클릭 등록·확장 설치·사용자 지정 설정, AI 예산, 키 회수.

import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId, AgentUsage, AgentView } from "@/lib/agentTypes";
import {
  agentName,
  cancelled,
  friendlyError,
  isOfficialAgent,
  manualEntry,
  stateLabel,
  withSealPassword,
  type AgentState,
  type Registration,
} from "@/lib/agents";
import { useCopy } from "@/lib/useCopy";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { FirstPaymentHint } from "@/components/FirstPaymentHint";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useSealContext } from "@/screens/wallet/useSeal";
import { CodeBox, StateTag } from "./ConnectPrimitives";
import { ManualRegister } from "./ManualRegister";
import { MandatePanel } from "./MandatePanel";
import { RevokeKey } from "./RevokeKey";
import type { Runner } from "./useConnectRunner";

const quietBtn = isWindow ? cn(secondaryBtn, "w-full") : cn(secondaryBtn, "w-full bg-bg border border-line");

function desktopSummary(state: AgentState, reg: Registration, view: AgentView | null): string {
  if (!reg.tool) {
    return t(
      "Claude 데스크톱 앱이 이 맥에 없습니다. 먼저 설치하고 다시 오십시오.",
      "The Claude Desktop app isn't on this Mac. Install it first, then come back.",
    );
  }
  if (reg.disabled) {
    return t(
      "확장이 설치되어 있지만 꺼져 있습니다. Claude 설정 → 확장 프로그램에서 Kura를 켜십시오.",
      "The extension is installed but turned off. Turn Kura on in Claude's Settings → Extensions.",
    );
  }
  if (state === "keyless") {
    if (!reg.keyed) {
      return t(
        "예전 확장으로 연결되어 있어 키가 없습니다. 확장을 다시 설치하면 이 AI만의 키가 연결됩니다.",
        "Connected with an older extension without a key. Reinstall the extension to link a key for this AI.",
      );
    }
    if (view?.registered && !view.key_file) {
      return t(
        "이 맥에서 키 파일을 찾지 못했거나 손상되었습니다. 확장을 다시 설치하면 새 키를 만들고 연결합니다.",
        "The key file on this Mac is missing or damaged. Reinstall the extension to create and link a new key.",
      );
    }
    if (view?.alive && !view.keyed) {
      return t(
        "실행 중인 Claude 데스크톱이 키를 읽지 못했습니다. Claude 데스크톱을 다시 시작하십시오.",
        "The running Claude Desktop couldn't read its key. Restart Claude Desktop.",
      );
    }
    return t(
      "이 지갑에 등록된 키가 없습니다. 확장을 다시 설치하면 이 AI만의 키를 만듭니다.",
      "No key is registered in this wallet. Reinstall the extension to create a key for this AI.",
    );
  }
  if (state === "live" || state === "set") {
    return t(
      "이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.",
      "Only requests signed with this AI's key count as its payments.",
    );
  }
  return t(
    "버튼을 누르면 키를 만들고 Claude 데스크톱에 확장 설치 창을 엽니다. 거기서 «설치»를 누르십시오.",
    "Press the button to create a key and open Claude Desktop's extension installer. Press Install there.",
  );
}

function customSummary(state: AgentState, view: AgentView | null): string {
  if (state === "live" || state === "set") {
    return t(
      "이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.",
      "Only requests signed with this AI's key count as its payments.",
    );
  }
  if (view?.registered && !view.key_file) {
    return t(
      "이 맥에서 키 파일을 찾지 못했습니다. 키를 다시 만들면 새로 서명할 수 있습니다.",
      "Couldn't find the key file on this Mac. Recreate the key to sign requests again.",
    );
  }
  if (view?.alive && !view.keyed) {
    return t(
      "실행 중인 AI가 키를 읽지 못했습니다. AI 앱을 다시 시작하십시오.",
      "The running AI couldn't read its key. Restart the AI app.",
    );
  }
  return t(
    "아래 설정 항목을 MCP 클라이언트에 넣으면 이 AI의 키로 연결됩니다.",
    "Add the entry below to your MCP client to connect with this AI's key.",
  );
}

function summary(id: AgentId, state: AgentState, reg: Registration, view: AgentView | null): string {
  if (id === "claude-desktop") return desktopSummary(state, reg, view);
  if (!isOfficialAgent(id)) return customSummary(state, view);
  if (state === "stale") {
    return t(
      "옛 설치 경로를 가리키고 있습니다. 다시 등록하면 이 앱으로 바로잡습니다.",
      "It points at an older install. Register again to point it at this app.",
    );
  }
  if (state === "keyless") {
    if (reg.keyed && view?.registered && !view.key_file) {
      return t(
        "이 맥에서 키 파일을 찾지 못했거나 손상되었습니다. 다시 등록하면 새 키를 만듭니다.",
        "The key file on this Mac is missing or damaged. Register again to create a new key.",
      );
    }
    return view?.alive && !view.keyed && reg.keyed
      ? t("실행 중인 AI가 키를 읽지 못했습니다. AI를 다시 시작하십시오.", "The running AI couldn't read its key. Restart the AI.")
      : t(
          "키 없이 등록된 연결입니다. 다시 등록하면 이 AI만의 키가 생깁니다.",
          "It's registered without a key. Register again to give this AI a key of its own.",
        );
  }
  if (state === "live" || state === "set") {
    return t("이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.", "Only requests signed with this AI's key count as its payments.");
  }
  if (!reg.tool) {
    if (id === "antigravity") {
      return t("이 맥에서 Antigravity를 찾지 못했습니다. 직접 등록할 수도 있습니다.", "Antigravity isn't on this Mac. You can still register it yourself.");
    }
    if (id === "cursor") {
      return t("이 맥에서 Cursor를 찾지 못했습니다. 직접 등록할 수도 있습니다.", "Cursor isn't on this Mac. You can still register it yourself.");
    }
    const cli = id === "codex" ? "codex" : "claude";
    return t(`${cli} 명령을 찾지 못했습니다. 직접 등록할 수도 있습니다.`, `Couldn't find the ${cli} command. You can still register it yourself.`);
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
  const seal = useSealContext();
  const [restoreCopied, copyRestore] = useCopy();
  const [customCopied, copyCustom] = useCopy();
  const [rekeyBusy, setRekeyBusy] = useState(false);
  const [rekeyError, setRekeyError] = useState<string | null>(null);
  const rekeyRunning = useRef(false);

  const isDesktop = id === "claude-desktop";
  const isCustom = !isOfficialAgent(id);
  const restore = runner.error?.restore_command ?? null;
  const registered = reg.on || reg.other || !!reg.disabled;
  const customSnippet = isCustom ? manualEntry(id, mcpPath) : "";

  async function recreateCustomKey() {
    if (rekeyRunning.current) return;
    rekeyRunning.current = true;
    setRekeyBusy(true);
    setRekeyError(null);
    try {
      await withSealPassword(seal.ask, t(`${id} 키 다시 만들기`, `Recreate key for ${id}`), (password) =>
        invoke<string>("prepare_agent_key", { id, password }),
      );
      onChanged();
    } catch (e) {
      if (e !== cancelled) setRekeyError(friendlyError(e, seal.block));
    } finally {
      rekeyRunning.current = false;
      setRekeyBusy(false);
    }
  }

  return (
    <div className="min-w-0 space-y-8">
      <section className="space-y-3">
        <div className="flex items-center justify-between gap-3">
          <h2 className="text-lg font-semibold tracking-tight text-ink-900 break-all">{agentName(id)}</h2>
          {isDesktop && reg.disabled ? (
            <StateTag label={t("확장 꺼져 있음", "Extension turned off")} />
          ) : (
            state && <StateTag ok={state === "live" || state === "set"} label={stateLabel(state)} />
          )}
        </div>
        <p className="text-sm leading-relaxed text-ink-500">
          {state ? summary(id, state, reg, view) : "\u00a0"}
        </p>

        {isDesktop ? (
          state && (
            !reg.tool ? (
              <button
                type="button"
                onClick={() => openUrl("https://claude.ai/download").catch(() => {})}
                className={quietBtn}
              >
                <ExternalLink size={14} /> {t("claude.ai/download 열기", "Open claude.ai/download")}
              </button>
            ) : (
              <button
                type="button"
                onClick={runner.connect}
                disabled={runner.busy}
                className={state === "live" || state === "set" || reg.disabled ? quietBtn : cn(primaryBtn, "w-full")}
              >
                {runner.busy ? (
                  <Loader2 size={15} className="animate-spin" />
                ) : registered ? (
                  t("확장 다시 설치", "Reinstall the extension")
                ) : (
                  t("Claude 데스크톱에 연결", "Connect Claude Desktop")
                )}
              </button>
            )
          )
        ) : isCustom ? (
          <div className="space-y-3">
            {view?.registered && !view.key_file && (
              <button
                type="button"
                onClick={() => void recreateCustomKey()}
                disabled={rekeyBusy}
                className={cn(primaryBtn, "w-full")}
              >
                {rekeyBusy ? <Loader2 size={15} className="animate-spin" /> : t("키 다시 만들기", "Recreate key")}
              </button>
            )}
            {rekeyError && <p role="alert" className="text-sm text-danger break-words">{rekeyError}</p>}
            {tempNoPath ? (
              <p className="text-sm leading-relaxed text-ink-500">
                {t("Kura를 응용 프로그램 폴더로 옮겨서 열면 설정 항목을 복사할 수 있습니다.", "Move Kura to Applications and open it from there to copy the config entry.")}
              </p>
            ) : (
              <div className="space-y-2.5">
                <CodeBox text={customSnippet} />
                <button
                  type="button"
                  onClick={() => copyCustom(customSnippet)}
                  className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
                >
                  {customCopied ? <Check size={12} /> : <Copy size={12} />}
                  {t("설정 항목 복사", "Copy config entry")}
                </button>
              </div>
            )}
          </div>
        ) : tempNoPath ? (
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

        {runner.notice && (
          <p role="status" className="text-sm leading-relaxed text-ok">{runner.notice}</p>
        )}

        {runner.error && (
          <div role="alert" className="space-y-2.5">
            <p className="text-sm leading-relaxed text-danger break-words">{runner.error.message}</p>
            {restore && (
              <>
                <p className="text-sm leading-relaxed text-ink-500">
                  {t(
                    "직접 등록이 또 실패하면 아래 명령으로 원래 등록을 되돌릴 수 있습니다.",
                    "If registering by hand fails too, this command puts the old entry back.",
                  )}
                </p>
                <CodeBox text={restore} />
                <button type="button" onClick={() => copyRestore(restore)} className={quietBtn}>
                  {restoreCopied ? <Check size={14} /> : <Copy size={14} />} {t("되돌리기 명령 복사", "Copy restore command")}
                </button>
              </>
            )}
          </div>
        )}

        {!isDesktop && !isCustom && !tempNoPath && state && (!reg.tool || runner.error) && (
          <ManualRegister id={id} mcpPath={mcpPath} onPrepared={onChanged} />
        )}
      </section>

      {(state === "set" || state === "live") && <FirstPaymentHint showRestartNotice={state !== "live"} />}
      {view?.registered && <MandatePanel id={id} view={view} usage={usage} onChanged={onChanged} />}
      {view?.registered && <RevokeKey id={id} onChanged={onChanged} />}
    </div>
  );
}
