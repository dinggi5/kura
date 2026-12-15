// AI 연결 화면 — Claude 데스크톱(.mcpb)·Claude Code 원클릭 연결 및 3초 상태 폴링.

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Plug } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentStatus, ConnectError, ConnectStatus } from "@/lib/types";
import { enter } from "@/components/ui";
import { SubPageShell } from "@/components/WindowShell";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { ClaudeCodeCard, ClaudeDesktopCard, OtherClientsCard } from "@/screens/connect/ClientCards";
import { connectEm as em, StaleInstallNote } from "@/screens/connect/ConnectPrimitives";

export function ConnectScreen({
  agent,
  ready,
  onClose,
}: {
  agent: AgentStatus;
  ready: boolean | null;
  onClose: () => void;
}) {
  const [status, setStatus] = useState<ConnectStatus | null>(null);
  const [desktopBusy, setDesktopBusy] = useState(false);
  const [desktopMsg, setDesktopMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [cliBusy, setCliBusy] = useState(false);
  const [cliError, setCliError] = useState<ConnectError | null>(null);

  const refresh = useCallback(() => {
    invoke<ConnectStatus>("get_connect_status").then(setStatus).catch(() => {});
  }, []);

  useEffect(() => {
    refresh();
    const h = setInterval(refresh, 3000);
    return () => clearInterval(h);
  }, [refresh]);

  const connectDesktop = async () => {
    setDesktopBusy(true);
    setDesktopMsg(null);
    try {
      await invoke("connect_claude_desktop");
      setDesktopMsg({
        ok: true,
        text: t(
          "Claude 데스크톱에 설치 창이 떴어요 — 거기서 '설치'를 누르면 끝나요.",
          "Claude desktop opened its installer — press Install there and you're done.",
        ),
      });
    } catch (e) {
      setDesktopMsg({ ok: false, text: String(e) });
    } finally {
      setDesktopBusy(false);
    }
  };

  const connectCode = async () => {
    setCliBusy(true);
    setCliError(null);
    try {
      await invoke("connect_claude_code");
      refresh();
    } catch (e) {
      // ConnectError 객체 또는 일반 문자열 에러를 모두 처리한다.
      const err = e as Partial<ConnectError> | undefined;
      setCliError(
        typeof err?.message === "string"
          ? { message: err.message, restore_command: err.restore_command ?? null }
          : { message: String(e), restore_command: null },
      );
    } finally {
      setCliBusy(false);
    }
  };

  // 공백이 포함된 앱 경로가 셸에서 분리되지 않도록 단일 인용 처리한다.
  const mcpPath = status?.mcp_path ?? "/Applications/Kura.app/Contents/MacOS/kura-mcp";
  const shellQuoted = `'${mcpPath.replace(/'/g, `'\\''`)}'`;
  const cliCommand = `claude mcp add --scope user kura -- ${shellQuoted}`;
  // 자동 등록 실패 시 기존 항목이 남아 있을 수 있어 remove 후 add 하는 수동 명령을 안내한다.
  const reRegisterCommand = `claude mcp remove --scope user kura; ${cliCommand}`;
  const tempNoPath = !!status?.temp_location && !status.mcp_path;
  const staleInstall = status?.installed_version_mismatch ?? null;
  const isReady =
    !!ready ||
    !!status?.cli_registered ||
    (!!status?.desktop_ext_installed && !status.desktop_ext_disabled);

  return (
    <SubPageShell
      icon={<Plug size={isWindow ? 18 : 13} />}
      title={t("AI 연결", "Connect an AI")}
      onClose={isWindow ? undefined : onClose}
    >
      <motion.div {...enter} className={cn("w-full flex flex-col", isWindow ? "gap-9" : "gap-3.5")}>
        <section
          className={cn(
            "px-5 py-4 rounded-[var(--radius-card)]",
            agent.connected ? "bg-ok-tint" : "bg-surface",
          )}
        >
          {agent.connected ? (
            <div className="flex items-center gap-2.5">
              <span className="relative flex w-2 h-2 shrink-0" aria-hidden>
                <span className="absolute inline-flex w-full h-full rounded-full bg-ok opacity-60 animate-ping" />
                <span className="relative inline-flex w-2 h-2 rounded-full bg-ok" />
              </span>
              <p className="text-md text-ink-900">
                {t(
                  <>
                    <b className={em}>연결돼 있어요.</b> AI가 결제를 요청하면 승인 팝업이 떠요.
                  </>,
                  <>
                    <b className={em}>Connected.</b> When the AI asks to pay, an approval window
                    opens.
                  </>,
                )}
              </p>
            </div>
          ) : isReady ? (
            <div className="flex items-start gap-2.5">
              <span
                className="mt-1.5 inline-flex w-2 h-2 shrink-0 rounded-full bg-ok opacity-75"
                aria-hidden
              />
              <p className="text-sm leading-relaxed text-ink-700">
                {t(
                  <>
                    <b className={em}>준비돼 있어요.</b> 다시 누를 건 없어요 — Claude를 켜면 알아서
                    붙고, Kura가 꺼져 있어도 결제를 요청할 때 깨워요.
                  </>,
                  <>
                    <b className={em}>You're set.</b> Nothing to press again — open Claude and it
                    attaches on its own, and it wakes Kura when it needs to pay.
                  </>,
                )}
              </p>
            </div>
          ) : (
            <p className="text-sm leading-relaxed text-ink-700">
              {t(
                <>
                  <b className={em}>아직 연결된 AI가 없어요.</b> 아래에서 쓰는 앱을 골라 연결하면,
                  AI가 잔액을 읽고 결제를 <b className={em}>요청</b>할 수 있어요. 승인은 언제나 이
                  앱에서 해요.
                </>,
                <>
                  <b className={em}>No AI is connected yet.</b> Pick the app you use below, and it
                  can read your balance and <b className={em}>ask</b> to pay. Approving always
                  happens here.
                </>,
              )}
            </p>
          )}
        </section>

        {staleInstall && status && (
          <StaleInstallNote installed={staleInstall} running={status.app_version} />
        )}

        <ClaudeDesktopCard
          status={status}
          busy={desktopBusy}
          msg={desktopMsg}
          onConnect={() => void connectDesktop()}
        />

        <ClaudeCodeCard
          status={status}
          tempNoPath={tempNoPath}
          cliCommand={cliCommand}
          reRegisterCommand={reRegisterCommand}
          busy={cliBusy}
          cliError={cliError}
          onConnect={() => void connectCode()}
        />

        <OtherClientsCard tempNoPath={tempNoPath} mcpPath={mcpPath} />
      </motion.div>
    </SubPageShell>
  );
}
