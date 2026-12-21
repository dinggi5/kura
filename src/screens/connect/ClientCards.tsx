// AI 연결 화면 «다른 앱» 안의 키 없는 연결(Claude 데스크톱 확장, 기타 MCP 앱).

import { openUrl } from "@tauri-apps/plugin-opener";
import { Bot, Check, Copy, ExternalLink, Loader2, MessageSquare } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL } from "@/lib/helpContent";
import { useCopy } from "@/lib/useCopy";
import type { ConnectStatus } from "@/lib/types";
import { primaryBtn, secondaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { ClientCard, CodeBox, StateTag, connectEm as em } from "./ConnectPrimitives";

const nestedSecondaryBtn = isWindow
  ? cn(secondaryBtn, "w-full")
  : cn(secondaryBtn, "w-full bg-bg border border-line hover:not-disabled:bg-surface-hover");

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
      icon={<MessageSquare size={15} />}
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
        <div className="space-y-3">
          <p>
            {t(
              "Claude 데스크톱 앱이 이 맥에 없습니다. 먼저 설치하고 다시 오십시오.",
              "The Claude desktop app isn't on this Mac. Install it first, then come back.",
            )}
          </p>
          <button
            type="button"
            onClick={() => openUrl("https://claude.ai/download").catch(() => {})}
            className={nestedSecondaryBtn}
          >
            <ExternalLink size={14} /> {t("claude.ai/download 열기", "Open claude.ai/download")}
          </button>
        </div>
      ) : (
        <div className="space-y-3">
          <p>
            {status?.desktop_ext_disabled
              ? t(
                  "확장이 설치되어 있지만 꺼져 있습니다. Claude 설정 → 확장 프로그램에서 Kura를 켜십시오.",
                  "The extension is installed but turned off. Turn Kura on in Claude's Settings → Extensions.",
                )
              : t(
                  "버튼을 누르면 Claude에 확장 설치 창이 뜹니다. 거기서 «설치»를 누르십시오.",
                  "Press the button and Claude opens its extension installer. Press Install there.",
                )}
          </p>
          <button
            type="button"
            onClick={onConnect}
            disabled={busy || !status}
            className={status?.desktop_ext_installed ? nestedSecondaryBtn : cn(primaryBtn, "w-full")}
          >
            {busy ? (
              <Loader2 size={15} className="animate-spin" />
            ) : status?.desktop_ext_installed ? (
              t("확장 다시 설치", "Reinstall the extension")
            ) : (
              t("Claude 데스크톱에 연결", "Connect Claude desktop")
            )}
          </button>
          {msg && (
            <p className={cn("text-sm leading-relaxed", msg.ok ? "text-ok" : "text-danger")}>
              {msg.text}
            </p>
          )}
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
    <ClientCard
      icon={<Bot size={15} />}
      title={t("다른 AI 앱 (Cursor 등)", "Other AI apps (such as Cursor)")}
    >
      {tempNoPath ? (
        <p>
          {t(
            <>
              앱이 임시 위치(디스크 이미지 등)에서 실행 중입니다. Kura를{" "}
              <b className={em}>응용 프로그램</b> 폴더로 옮겨서 실행하면 등록할 경로가 생깁니다.
            </>,
            <>
              The app is running from a temporary location (a disk image, for example). Move Kura to{" "}
              <b className={em}>Applications</b> and open it from there to get a path worth
              registering.
            </>,
          )}
        </p>
      ) : (
        <div className="space-y-3">
          <p>
            {t(
              "MCP를 지원하는 앱이면 어디든 붙일 수 있습니다. 이 경로를 서버로 등록하십시오:",
              "Any app that speaks MCP can use this. Register this path as the server:",
            )}
          </p>
          <CodeBox text={mcpPath} />
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => copyPath(mcpPath)}
              className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
            >
              {pathCopied ? <Check size={12} /> : <Copy size={12} />} {t("경로 복사", "Copy path")}
            </button>
            <button
              type="button"
              onClick={() => openUrl(`${GITHUB_URL}#readme`).catch(() => {})}
              className="inline-flex items-center gap-1.5 text-sm text-ink-500 hover:text-ok transition-colors"
            >
              <ExternalLink size={12} /> {t("GitHub 문서", "GitHub docs")}
            </button>
          </div>
        </div>
      )}
    </ClientCard>
  );
}
