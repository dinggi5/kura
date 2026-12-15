// AI 연결 화면 — Claude 데스크톱(.mcpb)·Claude Code 원클릭 연결 및 3초 상태 폴링.

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "framer-motion";
import { Plug } from "lucide-react";
import { cn } from "@/lib/cn";
import type { AgentStatus, ConnectError, ConnectStatus } from "@/lib/types";
import { cardBase, enter, shell } from "@/components/ui";
import { t } from "@/lib/i18n";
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
    <main className={shell}>
      <header className="w-full max-w-md flex items-center justify-between text-[12px] text-[var(--color-ink-500)]">
        <span className="flex items-center gap-2">
          <Plug size={12} className="text-[var(--color-accent)]" />
          {t("AI 연결", "Connect an AI")}
        </span>
        <button
          type="button"
          onClick={onClose}
          className="hover:text-[var(--color-ink-900)] dark:hover:text-[#E8E5DD] transition-colors"
        >
          {t("닫기", "Close")}
        </button>
      </header>

      <motion.div {...enter} className="w-full max-w-md flex flex-col gap-3">
        <section className={cn(cardBase, "px-5 py-4")}>
          {agent.connected ? (
            <div className="flex items-center gap-2.5">
              <span className="relative flex w-2 h-2 shrink-0" aria-hidden>
                <span className="absolute inline-flex w-full h-full rounded-full bg-[var(--color-accent)] opacity-60 animate-ping" />
                <span className="relative inline-flex w-2 h-2 rounded-full bg-[var(--color-accent)]" />
              </span>
              <p className="text-[13px] text-[var(--color-ink-700)] dark:text-[#E8E5DD]">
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
                className="mt-[7px] inline-flex w-2 h-2 shrink-0 rounded-full bg-[var(--color-accent)] opacity-70"
                aria-hidden
              />
              <p className="text-[12px] leading-relaxed text-[var(--color-ink-500)]">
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
            <p className="text-[12px] leading-relaxed text-[var(--color-ink-500)]">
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

      <div />
    </main>
  );
}
