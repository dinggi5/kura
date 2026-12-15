// AI 연결 화면의 클라이언트별 카드(Claude 데스크톱, Claude Code, 기타 MCP 앱).

import { openUrl } from "@tauri-apps/plugin-opener";
import { Bot, Check, Copy, ExternalLink, Loader2, MessageSquare, Terminal } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL } from "@/lib/helpContent";
import { useCopy } from "@/lib/useCopy";
import type { ConnectError, ConnectStatus } from "@/lib/types";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { ClientCard, CodeBox, StateTag, connectEm as em } from "./ConnectPrimitives";

export function ClaudeDesktopCard({
  status,
  busy,
  msg,
  onConnect,
}: {
  status: ConnectStatus | null;
  busy: boolean;
  msg: { ok: boolean; text: string } | null;
  onConnect: () => void;
}) {
  return (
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
            onClick={onConnect}
            disabled={busy || !status}
            className={cn(status?.desktop_ext_installed ? secondaryBtn : primaryBtn, "w-full")}
          >
            {busy ? (
              <Loader2 size={14} className="animate-spin" />
            ) : status?.desktop_ext_installed ? (
              t("확장 다시 설치", "Reinstall the extension")
            ) : (
              t("Claude 데스크톱에 연결", "Connect Claude desktop")
            )}
          </button>
          {msg && (
            <p
              className={cn(
                "text-[11px] leading-relaxed",
                msg.ok ? "text-[var(--color-accent)]" : "text-red-500/90",
              )}
            >
              {msg.text}
            </p>
          )}
        </div>
      )}
    </ClientCard>
  );
}

export function ClaudeCodeCard({
  status,
  tempNoPath,
  cliCommand,
  reRegisterCommand,
  busy,
  cliError,
  onConnect,
}: {
  status: ConnectStatus | null;
  tempNoPath: boolean;
  cliCommand: string;
  reRegisterCommand: string;
  busy: boolean;
  cliError: ConnectError | null;
  onConnect: () => void;
}) {
  const [copied, copy] = useCopy();
  const [restoreCopied, copyRestore] = useCopy();
  const restoreCmd = cliError?.restore_command ?? null;

  return (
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
              Registered. Run <b className={em}>claude</b> in any folder and it connects on its own.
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
              The app is running from a temporary location (a disk image, for example). Move Kura to{" "}
              <b className={em}>Applications</b>, open it from there, and connect again.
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
          <button type="button" onClick={onConnect} disabled={busy} className={cn(primaryBtn, "w-full")}>
            {busy ? (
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
                        위 명령의 <b>remove</b>는 되돌려 둔 기존 kura 등록도 지워요. 뒤의 add가 또
                        실패하면 아래 명령으로 원래대로 되돌릴 수 있어요.
                      </>,
                      <>
                        The <b>remove</b> above also deletes the kura entry we put back. If the add
                        after it fails again, this command restores it.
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
  );
}

export function OtherClientsCard({
  tempNoPath,
  mcpPath,
}: {
  tempNoPath: boolean;
  mcpPath: string;
}) {
  const [pathCopied, copyPath] = useCopy();

  return (
    <ClientCard icon={<Bot size={14} />} title={t("다른 AI 앱 (Cursor 등)", "Other AI apps (Cursor and friends)")}>
      {tempNoPath ? (
        <p>
          {t(
            <>
              앱이 임시 위치(디스크 이미지 등)에서 실행 중이에요. Kura를{" "}
              <b className={em}>응용 프로그램</b> 폴더로 옮겨서 실행하면 등록할 경로가 생겨요.
            </>,
            <>
              The app is running from a temporary location (a disk image, for example). Move Kura to{" "}
              <b className={em}>Applications</b> and open it from there to get a path worth
              registering.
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
  );
}
