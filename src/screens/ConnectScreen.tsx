// AI 연결 화면 — Claude 데스크톱(.mcpb)·Claude Code 원클릭 연결 및 3초 상태 폴링.

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import {
  Bot,
  Check,
  Copy,
  ExternalLink,
  Loader2,
  MessageSquare,
  Plug,
  Terminal,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL } from "@/lib/helpContent";
import { useCopy } from "@/lib/useCopy";
import type { AgentStatus, ConnectError, ConnectStatus } from "@/lib/types";
import { cardBase, enter, primaryBtn, secondaryBtn, shell } from "@/components/ui";
import { t } from "@/lib/i18n";

const em = "text-[var(--color-ink-700)] dark:text-[#E8E5DD]";

function CodeBox({ text }: { text: string }) {
  return (
    <div className="px-3 py-2 rounded-[10px] bg-[var(--color-ivory-100)] dark:bg-[var(--color-night-900)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] font-mono text-[11px] leading-relaxed text-[var(--color-ink-900)] dark:text-[#E8E5DD] select-all break-all">
      {text}
    </div>
  );
}

/** 임시 위치 실행 중 설치본 버전이 다를 때 표시하는 전역 경고(모든 클라이언트 카드에 공통 영향). */
function StaleInstallNote({ installed, running }: { installed: string; running: string }) {
  return (
    <div
      className={cn(
        "px-4 py-3 rounded-[var(--radius-card)]",
        "bg-amber-50 dark:bg-amber-950/30",
        "border border-amber-200 dark:border-amber-900/50",
      )}
    >
      <p className="text-[12px] leading-relaxed text-amber-800 dark:text-amber-300">
        {t(
          <>
            지금 이 앱은 <b>{running}</b> 버전인데, 이 맥에 설치된 Kura는 <b>{installed}</b> 버전이에요.
            어느 쪽으로 연결하든 AI는 <b>설치본</b>의 MCP를 실행해요 — 이 앱을{" "}
            <b>응용 프로그램</b> 폴더에 덮어써서 두 버전을 맞춘 뒤 쓰는 게 좋아요.
          </>,
          <>
            This app is <b>{running}</b>, but the Kura installed on this Mac is <b>{installed}</b>.
            However you connect, the AI runs the MCP from the <b>installed</b> copy — copy this app
            over the one in <b>Applications</b> so the two match, then connect.
          </>,
        )}
      </p>
    </div>
  );
}

function StateTag({ ok, label }: { ok?: boolean; label: string }) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 text-[11px] tracking-tight",
        ok ? "text-[var(--color-accent)]" : "text-[var(--color-ink-300)]",
      )}
    >
      {ok && <Check size={11} />}
      {label}
    </span>
  );
}

function ClientCard({
  icon,
  title,
  tag,
  children,
}: {
  icon: React.ReactNode;
  title: string;
  tag?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <section className={cn(cardBase, "px-5 py-4")}>
      <div className="flex items-center justify-between">
        <h2 className="flex items-center gap-2 text-[13px] tracking-tight text-[var(--color-ink-700)] dark:text-[#E8E5DD]">
          <span className="text-[var(--color-ink-300)]">{icon}</span>
          {title}
        </h2>
        {tag}
      </div>
      <div className="mt-3 text-[12px] leading-relaxed text-[var(--color-ink-500)]">{children}</div>
    </section>
  );
}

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
  const [copied, copy] = useCopy();
  const [pathCopied, copyPath] = useCopy();
  const [restoreCopied, copyRestore] = useCopy();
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
  const restoreCmd = cliError?.restore_command ?? null;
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

        <ClientCard
          icon={<MessageSquare size={14} />}
          title={t("Claude 데스크톱", "Claude desktop")}
          tag={
            status &&
            (status.desktop_ext_installed && status.desktop_ext_disabled ? (
              <StateTag label={t("확장 꺼져 있음", "Extension turned off")} />
            ) : status.desktop_ext_installed ? (
              <StateTag ok label={t("확장 설치됨", "Extension installed")} />
            ) : status.desktop_installed ? undefined : (
              <StateTag label={t("앱 미설치", "App not installed")} />
            ))
          }
        >
          {status && !status.desktop_installed ? (
            <div className="space-y-2.5">
              <p>
                {t(
                  "Claude 데스크톱 앱이 이 맥에 없어요. 먼저 설치하고 다시 오세요.",
                  "The Claude desktop app isn't on this Mac. Install it first, then come back.",
                )}
              </p>
              <button
                type="button"
                onClick={() => openUrl("https://claude.ai/download").catch(() => {})}
                className={cn(secondaryBtn, "w-full")}
              >
                <ExternalLink size={13} /> {t("claude.ai/download 열기", "Open claude.ai/download")}
              </button>
            </div>
          ) : (
            <div className="space-y-2.5">
              <p>
                {status?.desktop_ext_disabled
                  ? t(
                      "확장은 깔려 있는데 꺼져 있어요. Claude 설정 → 확장 프로그램에서 Kura를 켜면 돼요.",
                      "The extension is installed but turned off. Turn Kura on in Claude's Settings → Extensions.",
                    )
                  : t(
                      "버튼을 누르면 Claude에 확장 설치 창이 떠요. 거기서 '설치'만 누르면 돼요.",
                      "Press the button and Claude opens its extension installer. Press Install there.",
                    )}
              </p>
              <button
                type="button"
                onClick={() => void connectDesktop()}
                disabled={desktopBusy || !status}
                className={cn(
                  status?.desktop_ext_installed ? secondaryBtn : primaryBtn,
                  "w-full",
                )}
              >
                {desktopBusy ? (
                  <Loader2 size={14} className="animate-spin" />
                ) : status?.desktop_ext_installed ? (
                  t("확장 다시 설치", "Reinstall the extension")
                ) : (
                  t("Claude 데스크톱에 연결", "Connect Claude desktop")
                )}
              </button>
              {desktopMsg && (
                <p
                  className={cn(
                    "text-[11px] leading-relaxed",
                    desktopMsg.ok ? "text-[var(--color-accent)]" : "text-red-500/90",
                  )}
                >
                  {desktopMsg.text}
                </p>
              )}
            </div>
          )}
        </ClientCard>

        <ClientCard
          icon={<Terminal size={14} />}
          title="Claude Code"
          tag={
            status &&
            (status.cli_registered ? (
              <StateTag ok label={t("등록됨", "Registered")} />
            ) : status.cli_registered_other ? (
              <StateTag label={t("다른 경로 등록됨", "Points elsewhere")} />
            ) : status.cli_path ? undefined : (
              <StateTag label={t("CLI 못 찾음", "CLI not found")} />
            ))
          }
        >
          {status?.cli_registered ? (
            <p>
              {t(
                <>
                  등록돼 있어요. 아무 폴더에서나 <b className={em}>claude</b>를 실행하면 자동으로
                  연결돼요.
                </>,
                <>
                  Registered. Run <b className={em}>claude</b> in any folder and it connects on its
                  own.
                </>,
              )}
            </p>
          ) : tempNoPath ? (
            <p>
              {t(
                <>
                  앱이 임시 위치(디스크 이미지 등)에서 실행 중이에요. Kura를{" "}
                  <b className={em}>응용 프로그램</b> 폴더로 옮겨서 실행한 뒤 다시 연결하세요.
                </>,
                <>
                  The app is running from a temporary location (a disk image, for example). Move
                  Kura to <b className={em}>Applications</b>, open it from there, and connect again.
                </>,
              )}
            </p>
          ) : status?.cli_path ? (
            <div className="space-y-2.5">
              <p>
                {status.cli_registered_other
                  ? t(
                      "kura 등록이 있지만 다른 경로(옛 설치 등)를 가리키고 있어요. 다시 등록하면 이 앱으로 바로잡아요.",
                      "A kura entry exists, but it points somewhere else (an older install). Registering again points it at this app.",
                    )
                  : t(
                      "버튼 한 번으로 등록돼요. 다음 claude 실행부터 어느 폴더에서든 연결돼요.",
                      "One button registers it. From the next claude run on, it works in any folder.",
                    )}
              </p>
              <button
                type="button"
                onClick={() => void connectCode()}
                disabled={cliBusy}
                className={cn(primaryBtn, "w-full")}
              >
                {cliBusy ? (
                  <Loader2 size={14} className="animate-spin" />
                ) : status.cli_registered_other ? (
                  t("이 앱으로 다시 등록", "Point it at this app")
                ) : (
                  t("Claude Code에 연결", "Connect Claude Code")
                )}
              </button>
              {cliError && (
                <div className="space-y-2">
                  <p className="text-[11px] leading-relaxed text-red-500/90">{cliError.message}</p>
                  <CodeBox text={reRegisterCommand} />
                  <button
                    type="button"
                    onClick={() => copy(reRegisterCommand)}
                    className={cn(secondaryBtn, "w-full")}
                  >
                    {copied ? <Check size={13} /> : <Copy size={13} />} {t("명령 복사", "Copy command")}
                  </button>
                  {restoreCmd && (
                    <div className="space-y-2 pt-1">
                      <p className="text-[11px] leading-relaxed text-amber-700 dark:text-amber-400">
                        {t(
                          <>
                            위 명령의 <b>remove</b>는 되돌려 둔 기존 kura 등록도 지워요. 뒤의 add가
                            또 실패하면 아래 명령으로 원래대로 되돌릴 수 있어요.
                          </>,
                          <>
                            The <b>remove</b> above also deletes the kura entry we put back. If the
                            add after it fails again, this command restores it.
                          </>,
                        )}
                      </p>
                      <CodeBox text={restoreCmd} />
                      <button
                        type="button"
                        onClick={() => copyRestore(restoreCmd)}
                        className={cn(secondaryBtn, "w-full")}
                      >
                        {restoreCopied ? <Check size={13} /> : <Copy size={13} />}{" "}
                        {t("되돌리기 명령 복사", "Copy restore command")}
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          ) : (
            <div className="space-y-2.5">
              <p>
                {t(
                  "claude 명령을 찾지 못했어요. Claude Code를 쓰고 있다면 터미널에서 직접 등록하세요:",
                  "Couldn't find the claude command. If you use Claude Code, register it yourself in a terminal:",
                )}
              </p>
              <CodeBox text={cliCommand} />
              <button
                type="button"
                onClick={() => copy(cliCommand)}
                className={cn(secondaryBtn, "w-full")}
              >
                {copied ? <Check size={13} /> : <Copy size={13} />} {t("명령 복사", "Copy command")}
              </button>
            </div>
          )}
        </ClientCard>

        <ClientCard icon={<Bot size={14} />} title={t("다른 AI 앱 (Cursor 등)", "Other AI apps (Cursor and friends)")}>
          {tempNoPath ? (
            <p>
              {t(
                <>
                  앱이 임시 위치(디스크 이미지 등)에서 실행 중이에요. Kura를{" "}
                  <b className={em}>응용 프로그램</b> 폴더로 옮겨서 실행하면 등록할 경로가 생겨요.
                </>,
                <>
                  The app is running from a temporary location (a disk image, for example). Move
                  Kura to <b className={em}>Applications</b> and open it from there to get a path
                  worth registering.
                </>,
              )}
            </p>
          ) : (
          <div className="space-y-2.5">
            <p>
              {t(
                "MCP를 지원하는 앱이면 어디든 붙어요. 서버로 이 경로를 등록하면 돼요:",
                "Any app that speaks MCP can use this. Register this path as the server:",
              )}
            </p>
            <CodeBox text={mcpPath} />
            <div className="flex items-center justify-between gap-2">
              <button
                type="button"
                onClick={() => copyPath(mcpPath)}
                className="inline-flex items-center gap-1 text-[11px] text-[var(--color-ink-500)] hover:text-[var(--color-accent)] transition-colors"
              >
                {pathCopied ? <Check size={11} /> : <Copy size={11} />} {t("경로 복사", "Copy path")}
              </button>
              <button
                type="button"
                onClick={() => openUrl(`${GITHUB_URL}#readme`).catch(() => {})}
                className="inline-flex items-center gap-1 text-[11px] text-[var(--color-ink-500)] hover:text-[var(--color-accent)] transition-colors"
              >
                <ExternalLink size={11} /> {t("GitHub 문서", "GitHub docs")}
              </button>
            </div>
          </div>
          )}
        </ClientCard>
      </motion.div>

      <div />
    </main>
  );
}
