// AI 연결 화면 오른쪽 상세 — 상태·연결·AI 예산·최근 결제·키 회수.

import { useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentId, AgentUsage, AgentView } from "@/lib/agentTypes";
import type { HistoryEntry } from "@/lib/types";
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
import { Empty, Eyebrow, GhostButton, Loading, PageTitle, Skel, Tag, useDelayed } from "@/components/win";
import { FirstPaymentHint } from "@/components/FirstPaymentHint";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { useSealContext } from "@/screens/wallet/useSeal";
import { HistoryList } from "@/screens/history/HistoryList";
import { agentSummary } from "./agentSummary";
import { CodeBox, StateTag } from "./ConnectPrimitives";
import { ManualRegister } from "./ManualRegister";
import { MandatePanel } from "./MandatePanel";
import { RevokeKey } from "./RevokeKey";
import type { Runner } from "./useConnectRunner";

const quietBtn = isWindow ? cn(secondaryBtn, "w-full") : cn(secondaryBtn, "w-full bg-bg border border-line");
const winPrimaryPill = cn(
  "h-9 px-4 inline-flex items-center justify-center gap-1.5 rounded-[var(--radius-pill)]",
  "text-md font-semibold tracking-tight bg-ok text-ok-fg",
  "transition-colors duration-[var(--duration-fast)] hover:not-disabled:bg-ok-hover",
  "disabled:opacity-40 disabled:cursor-not-allowed",
);

const RECENT_LIMIT = 10;

export function AgentDetail({
  id,
  state,
  reg,
  view,
  usage,
  entries,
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
  entries?: HistoryEntry[] | null;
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
  const late = useDelayed(state === null, 150);

  const isDesktop = id === "claude-desktop";
  const isCustom = !isOfficialAgent(id);
  const restore = runner.error?.restore_command ?? null;
  const registered = reg.on || reg.other || !!reg.disabled;
  const customSnippet = isCustom ? manualEntry(id, mcpPath) : "";
  const connected = state === "live" || state === "set";

  const recent = useMemo(() => {
    if (!entries) return null;
    return entries
      .filter((e) => e.agent === id)
      .sort((a, b) => b.ts - a.ts)
      .slice(0, RECENT_LIMIT);
  }, [entries, id]);

  const blockedMandateCount = useMemo(
    () => (entries ?? []).filter((e) => e.agent === id && e.status === "blocked" && Boolean(e.mandate)).length,
    [entries, id],
  );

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

  const tagTone =
    isDesktop && reg.disabled
      ? "idle"
      : state === "live" || state === "set"
        ? "ok"
        : state === "stale" || state === "keyless"
          ? "bad"
          : "idle";
  const tagText = isDesktop && reg.disabled
    ? t("확장 꺼져 있음", "Extension turned off")
    : state ? stateLabel(state) : "";

  return (
    <div className={cn("min-w-0", isWindow ? "space-y-10" : "space-y-8")}>
      <section className={cn(isWindow ? "space-y-4" : "space-y-3")}>
        {isWindow ? (
          <div>
            <Eyebrow className="mb-1">{t("AI 연결", "Connect AI")}</Eyebrow>
            <PageTitle title={agentName(id)} sub={id === "antigravity" ? "Google · Gemini" : undefined} />
            {state === null ? (
              <div className="mt-3 flex flex-col gap-2.5" aria-hidden>
                {late && (
                  <>
                    <Skel className="h-5 w-16 rounded-full" />
                    <Skel className="h-3.5 w-3/5" />
                  </>
                )}
              </div>
            ) : (
              <>
                <div className="mt-3 flex flex-wrap items-center gap-1.5">
                  <Tag tone={tagTone}>{tagText}</Tag>
                  {blockedMandateCount > 0 && (
                    <Tag tone="bad">
                      {t(`AI 예산 밖 막음 ${blockedMandateCount}`, `Blocked outside budget ${blockedMandateCount}`)}
                    </Tag>
                  )}
                </div>
                <p className="mt-3 text-md leading-relaxed text-ink-500 max-w-[640px]">
                  {agentSummary(id, state, reg, view)}
                </p>
              </>
            )}
          </div>
        ) : (
          <>
            <div className="flex items-center justify-between gap-3">
              <h2 className="text-lg font-semibold tracking-tight text-ink-900 break-all">{agentName(id)}</h2>
              {isDesktop && reg.disabled ? (
                <StateTag label={t("확장 꺼져 있음", "Extension turned off")} />
              ) : (
                state && <StateTag ok={connected} label={stateLabel(state)} />
              )}
            </div>
            <p className="text-sm leading-relaxed text-ink-500">
              {state ? agentSummary(id, state, reg, view) : "\u00a0"}
            </p>
          </>
        )}

        {isDesktop ? (
          state && (
            !reg.tool ? (
              isWindow ? (
                <GhostButton onClick={() => void openUrl("https://claude.ai/download").catch(() => {})}>
                  <ExternalLink size={13} /> {t("claude.ai/download 열기", "Open claude.ai/download")}
                </GhostButton>
              ) : (
                <button
                  type="button"
                  onClick={() => openUrl("https://claude.ai/download").catch(() => {})}
                  className={quietBtn}
                >
                  <ExternalLink size={14} /> {t("claude.ai/download 열기", "Open claude.ai/download")}
                </button>
              )
            ) : isWindow ? (
              connected || reg.disabled ? (
                <GhostButton onClick={runner.connect} disabled={runner.busy}>
                  {runner.busy && <Loader2 size={13} className="animate-spin" />}
                  {t("확장 다시 설치", "Reinstall the extension")}
                </GhostButton>
              ) : (
                <button type="button" onClick={runner.connect} disabled={runner.busy} className={winPrimaryPill}>
                  {runner.busy && <Loader2 size={14} className="animate-spin" />}
                  {registered ? t("확장 다시 설치", "Reinstall the extension") : t("Claude 데스크톱에 연결", "Connect Claude Desktop")}
                </button>
              )
            ) : (
              <button
                type="button"
                onClick={runner.connect}
                disabled={runner.busy}
                className={connected || reg.disabled ? quietBtn : cn(primaryBtn, "w-full")}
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
                className={isWindow ? winPrimaryPill : cn(primaryBtn, "w-full")}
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
            isWindow ? (
              connected ? (
                <GhostButton onClick={runner.connect} disabled={runner.busy}>
                  {runner.busy && <Loader2 size={13} className="animate-spin" />}
                  {t("다시 등록", "Register again")}
                </GhostButton>
              ) : (
                <button type="button" onClick={runner.connect} disabled={runner.busy} className={winPrimaryPill}>
                  {runner.busy && <Loader2 size={14} className="animate-spin" />}
                  {registered ? t("다시 등록", "Register again") : t("연결", "Connect")}
                </button>
              )
            ) : (
              <button
                type="button"
                onClick={runner.connect}
                disabled={runner.busy}
                className={connected ? quietBtn : cn(primaryBtn, "w-full")}
              >
                {runner.busy ? <Loader2 size={15} className="animate-spin" /> : registered ? t("다시 등록", "Register again") : t("연결", "Connect")}
              </button>
            )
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

      {connected && (!isWindow || recent === null || recent.length === 0) && (
        <FirstPaymentHint showRestartNotice={state !== "live"} />
      )}
      {view?.registered && <MandatePanel id={id} view={view} usage={usage} onChanged={onChanged} />}

      {isWindow && (
        <section>
          <Eyebrow className="mb-3">{t("이 AI의 최근 결제", "Recent payments by this AI")}</Eyebrow>
          {recent === null ? (
            <Loading />
          ) : recent.length === 0 ? (
            <Empty title={t("이 AI의 결제가 아직 없습니다.", "No payments by this AI yet.")} />
          ) : (
            <HistoryList entries={recent} />
          )}
        </section>
      )}

      {view?.registered && (
        <div className={cn(isWindow && "pt-2")}>
          <RevokeKey id={id} onChanged={onChanged} />
        </div>
      )}
    </div>
  );
}
