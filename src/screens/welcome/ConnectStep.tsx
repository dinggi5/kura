// 첫 실행 환영 투어 내 원클릭 AI·자동 시작 연결 단계. 이 맥에서 찾은 AI만 보여 준다.

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentView } from "@/lib/agentTypes";
import {
  AGENT_NAME,
  CONNECT_COMMAND,
  cancelled,
  errText,
  friendlyError,
  registration,
  withSealPassword,
} from "@/lib/agents";
import { isSealBlocked, isSealNeedsUnlock } from "@/lib/seal";
import type { ConnectStatus } from "@/lib/types";
import { primaryBtn, secondaryBtn, Switch } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useSealContext } from "@/screens/wallet/useSeal";

const em = "font-semibold text-ink-900";
const BATCH_IDS = ["antigravity", "claude-code", "codex", "cursor"] as const;
type BatchAgentId = (typeof BATCH_IDS)[number];

function StepRow({
  title,
  desc,
  done,
  doneLabel,
  hint,
  checked,
  onToggle,
}: {
  title: string;
  desc: string;
  done: boolean;
  doneLabel?: string;
  hint?: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 py-2.5">
      <div className="min-w-0">
        <p className="text-md font-medium tracking-tight text-ink-900">{title}</p>
        <p className="mt-0.5 text-sm leading-snug text-ink-500">{desc}</p>
      </div>
      {hint && !done ? (
        <span className="shrink-0 text-right text-sm leading-snug text-ink-500">{hint}</span>
      ) : done ? (
        <span className="shrink-0 inline-flex items-center gap-1 text-sm font-medium text-ok">
          <Check size={13} /> {doneLabel ?? t("완료", "Done")}
        </span>
      ) : (
        <Switch checked={checked} onToggle={onToggle} label={title} />
      )}
    </div>
  );
}

const DESC: Record<BatchAgentId, [string, string]> = {
  antigravity: ["설정 파일에 바로 등록합니다", "Registers straight into its settings"],
  "claude-code": ["어느 폴더에서 claude를 켜도 붙습니다", "Attaches in any folder you run claude in"],
  codex: ["어느 폴더에서 codex를 켜도 붙습니다", "Attaches in any folder you run codex in"],
  cursor: ["설정 파일에 바로 등록합니다", "Registers straight into its settings"],
};

/** 투어 내 원클릭 AI 연결 단계. 사용자가 "연결하기"를 누를 때만 설정을 바꾼다. */
export function ConnectStep({ onSettled }: { onSettled: () => void }) {
  const seal = useSealContext();
  const [status, setStatus] = useState<ConnectStatus | null>(null);
  const [agents, setAgents] = useState<AgentView[] | null>(null);
  const [autostartOn, setAutostartOn] = useState<boolean | null>(null);
  const [skip, setSkip] = useState<Partial<Record<BatchAgentId, boolean>>>({});
  const [pickAutostart, setPickAutostart] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ errors: string[]; ok: BatchAgentId[] } | null>(null);
  const [desktopBusy, setDesktopBusy] = useState(false);
  const [desktopMsg, setDesktopMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const actionRunning = useRef(false);
  const fetchGen = useRef(0);

  const refresh = useCallback(async () => {
    const gen = ++fetchGen.current;
    const [st, ag] = await Promise.all([
      invoke<ConnectStatus>("get_connect_status").catch(() => null),
      invoke<AgentView[]>("get_agents").catch(() => [] as AgentView[]),
    ]);
    if (gen !== fetchGen.current) return;
    if (st) setStatus(st);
    setAgents(ag);
  }, []);

  useEffect(() => {
    void refresh();
    invoke<boolean>("get_autostart").then(setAutostartOn).catch(() => setAutostartOn(false));
  }, [refresh]);

  const viewOf = (id: string) => agents?.find((a) => a.id === id) ?? null;
  const tempNoPath = !!status && status.temp_location && !status.mcp_path;
  const isDone = (id: BatchAgentId) => {
    const r = registration(status, id);
    const v = viewOf(id);
    return (r.on && r.keyed && !r.other && !!v?.registered && v.key_file) || !!result?.ok.includes(id);
  };
  const desktopView = viewOf("claude-desktop");
  const desktopDone =
    !!status &&
    status.desktop_ext_installed &&
    !status.desktop_ext_disabled &&
    status.desktop_ext_keyed &&
    !!desktopView?.registered &&
    desktopView.key_file;
  const desktopActionable = !!status && status.desktop_installed && !desktopDone && !status.desktop_ext_disabled;
  const shown = BATCH_IDS.filter((id) => registration(status, id).tool && (!tempNoPath || isDone(id)));
  const todo = shown.filter((id) => !isDone(id) && !skip[id]);
  const loaded = !!status && agents !== null && autostartOn !== null;
  const actionable = loaded && (shown.some((id) => !isDone(id)) || !autostartOn || desktopActionable);
  useEffect(() => {
    if (loaded && !actionable && !result) onSettled();
    // 초기 감지 시점 1회만 판정(사용자가 스위치를 꺼서 비활성화한 경우와 구분).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded]);

  if (!status || agents === null || autostartOn === null) {
    return (
      <div className="flex justify-center py-6 text-ink-300">
        <Loader2 size={16} className="animate-spin" />
      </div>
    );
  }

  const doAutostart = !autostartOn && pickAutostart;
  const nothingToDo = todo.length === 0 && !doAutostart;
  const locked = busy || desktopBusy;

  const run = async () => {
    if (actionRunning.current) return;
    actionRunning.current = true;
    setBusy(true);
    const errors: string[] = [];
    const ok: BatchAgentId[] = [];
    // 봉인이 잠겨 있으면 비밀번호를 한 번만 묻고 같은 실행 안에서만 다시 쓴다.
    let password: string | null = null;
    let declined = false;
    try {
      if (doAutostart) {
        await invoke("set_autostart", { enabled: true })
          .then(() => setAutostartOn(true))
          .catch((e) => errors.push(t(`자동 시작: ${String(e)}`, `Start at login: ${String(e)}`)));
      }
      for (const id of todo) {
        if (declined) break;
        const attempt = () => invoke(CONNECT_COMMAND[id], { password });
        try {
          await attempt().catch(async (e) => {
            if (!isSealNeedsUnlock(errText(e)) || password) throw e;
            password = await seal.ask(t("AI 연결", "Connect an AI"));
            if (!password) {
              declined = true;
              return;
            }
            await attempt();
          });
          if (!declined) ok.push(id);
        } catch (e) {
          const text = errText(e);
          const msg = isSealNeedsUnlock(text)
            ? t("비밀번호가 맞지 않습니다.", "That password didn't match.")
            : friendlyError(e, seal.block);
          errors.push(`${AGENT_NAME[id]}: ${msg}`);
          if (isSealBlocked(text)) break;
        }
      }
      if (declined) errors.push(t("비밀번호를 넣지 않아 연결하지 않았습니다.", "No password was entered, so nothing was connected."));
      password = null;
      await refresh();
      setResult({ errors, ok });
      onSettled();
    } finally {
      actionRunning.current = false;
      setBusy(false);
    }
  };

  const openDesktopInstaller = async () => {
    if (actionRunning.current) return;
    actionRunning.current = true;
    setDesktopBusy(true);
    setDesktopMsg(null);
    try {
      await withSealPassword(
        seal.ask,
        t(`${AGENT_NAME["claude-desktop"]} 연결`, `Connect ${AGENT_NAME["claude-desktop"]}`),
        (password) => invoke("connect_claude_desktop", { password }),
      );
      setDesktopMsg({
        ok: true,
        text: t(
          "Claude 데스크톱에 설치 창이 떴습니다. 거기서 «설치»를 누르면 끝납니다.",
          "Claude Desktop opened its installer. Press Install there and you're done.",
        ),
      });
      await refresh();
      onSettled();
    } catch (e) {
      if (e !== cancelled) {
        setDesktopMsg({ ok: false, text: friendlyError(e, seal.block) });
      }
    } finally {
      actionRunning.current = false;
      setDesktopBusy(false);
    }
  };

  return (
    <div className="space-y-3.5">
      <p>
        {t(
          <>
            한 번 연결해 두면 <b className={em}>다시 누를 일이 없습니다.</b> AI를 켤 때마다 알아서 붙습니다.
          </>,
          <>
            Connect once and <b className={em}>you never have to again.</b> The AI attaches every time you open it.
          </>,
        )}
      </p>

      <div className="flex flex-col gap-1">
        {shown.map((id) => (
          <StepRow
            key={id}
            title={AGENT_NAME[id]}
            desc={t(...DESC[id])}
            done={isDone(id)}
            checked={!skip[id]}
            onToggle={() => setSkip((s) => ({ ...s, [id]: !s[id] }))}
          />
        ))}
        <StepRow
          title={t("로그인할 때 Kura 켜기", "Open Kura at login")}
          desc={t("메뉴 막대에 조용히 떠 있습니다", "Sits quietly in the menu bar")}
          done={autostartOn}
          checked={pickAutostart}
          onToggle={() => setPickAutostart((v) => !v)}
        />
      </div>

      {status.desktop_installed && (
        <div className="space-y-2 pt-1">
          <div className="flex items-center justify-between gap-3 py-1">
            <div className="min-w-0">
              <p className="text-md font-medium tracking-tight text-ink-900">{AGENT_NAME["claude-desktop"]}</p>
              <p className="mt-0.5 text-sm leading-snug text-ink-500">
                {status.desktop_ext_disabled
                  ? t("확장이 꺼져 있습니다. Claude 설정에서 켜십시오", "Extension is turned off in Claude Settings")
                  : desktopDone
                    ? t("확장과 키가 연결되어 있습니다", "Extension and key are connected")
                    : t("별도 설치 창에서 «설치»를 누릅니다", "Opens Claude's installer — press Install there")}
              </p>
            </div>
            {desktopDone ? (
              <span className="shrink-0 inline-flex items-center gap-1 text-sm font-medium text-ok">
                <Check size={13} /> {t("완료", "Done")}
              </span>
            ) : status.desktop_ext_disabled ? (
              <span className="shrink-0 text-sm text-ink-500">{t("확장 꺼짐", "Turned off")}</span>
            ) : (
              <button
                type="button"
                onClick={() => void openDesktopInstaller()}
                disabled={locked}
                className={cn(secondaryBtn, "shrink-0 h-8 px-3 text-sm")}
              >
                {desktopBusy ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : status.desktop_ext_installed ? (
                  t("다시 설치", "Reinstall")
                ) : (
                  t("설치 창 열기", "Open installer")
                )}
              </button>
            )}
          </div>
          {desktopMsg && (
            <p className={cn("text-sm leading-relaxed break-words", desktopMsg.ok ? "text-ok" : "text-danger")}>
              {desktopMsg.text}
            </p>
          )}
        </div>
      )}

      <p className="text-sm text-ink-500">
        {tempNoPath
          ? t("Kura를 응용 프로그램 폴더로 옮겨서 열면 연결할 수 있습니다.", "Move Kura to Applications and open it from there to connect.")
          : shown.length < BATCH_IDS.length
            ? t("나머지는 나중에 AI 연결에서 할 수 있습니다.", "You can do the rest later in Connect an AI.")
            : null}
      </p>

      {result ? (
        <div className="space-y-1.5 pt-1">
          {result.errors.length === 0 ? (
            <div className="space-y-1 text-center">
              <p className="flex items-center justify-center gap-1.5 text-sm font-medium text-ok">
                <Check size={14} />
                {result.ok.length > 0
                  ? t("연결했습니다.", "Connected.")
                  : t("설정을 적용했습니다.", "Settings applied.")}
              </p>
              {result.ok.length > 0 && (
                <p className="text-sm text-ink-500">
                  {t(
                    "열려 있는 AI 앱을 다시 시작해야 연결이 적용됩니다.",
                    "Restart any open AI app for the connection to take effect.",
                  )}
                </p>
              )}
            </div>
          ) : (
            <>
              {result.errors.map((e) => (
                <p key={e} className="text-sm leading-relaxed text-danger break-words">
                  {e}
                </p>
              ))}
              <p className="text-sm text-ink-500">
                {t("나머지는 AI 연결 화면에서 다시 할 수 있습니다.", "You can finish from the Connect an AI screen.")}
              </p>
            </>
          )}
        </div>
      ) : (
        !nothingToDo && (
          <button type="button" onClick={() => void run()} disabled={locked} className={cn(primaryBtn, "w-full")}>
            {busy ? <Loader2 size={15} className="animate-spin" /> : t("연결하기", "Connect")}
          </button>
        )
      )}
    </div>
  );
}
