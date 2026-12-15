// 첫 실행 환영 투어 내 원클릭 AI·자동 시작 연결 단계.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Loader2 } from "lucide-react";
import { cn } from "@/lib/cn";
import type { ConnectError, ConnectStatus } from "@/lib/types";
import { primaryBtn, Switch } from "@/components/ui";
import { t } from "@/lib/i18n";

const em = "text-[var(--color-ink-700)] dark:text-[#E8E5DD]";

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
        <p className="text-[13px] tracking-tight text-[var(--color-ink-700)] dark:text-[#E8E5DD]">
          {title}
        </p>
        <p className="mt-0.5 text-[11px] leading-snug text-[var(--color-ink-300)]">{desc}</p>
      </div>
      {hint && !done ? (
        <span className="shrink-0 text-right text-[11px] leading-snug text-[var(--color-ink-500)]">
          {hint}
        </span>
      ) : done ? (
        <span className="shrink-0 inline-flex items-center gap-1 text-[11px] text-[var(--color-accent)]">
          <Check size={12} /> {doneLabel ?? t("돼 있어요", "Done")}
        </span>
      ) : (
        <Switch checked={checked} onToggle={onToggle} label={title} />
      )}
    </div>
  );
}

/** 투어 내 원클릭 AI 연결 단계. 사용자가 "연결하기"를 누를 때만 설정을 변경하며,
 *  Claude 데스크톱 설치 창이 포커스를 가져가므로 데스크톱 연결을 마지막에 실행한다. */
export function ConnectStep({ onSettled }: { onSettled: () => void }) {
  const [status, setStatus] = useState<ConnectStatus | null>(null);
  const [autostartOn, setAutostartOn] = useState<boolean | null>(null);
  const [pickCode, setPickCode] = useState(true);
  const [pickDesktop, setPickDesktop] = useState(true);
  const [pickAutostart, setPickAutostart] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{
    errors: string[];
    codeOk: boolean;
    desktopOpened: boolean;
  } | null>(null);

  useEffect(() => {
    invoke<ConnectStatus>("get_connect_status").then(setStatus).catch(() => {});
    invoke<boolean>("get_autostart").then(setAutostartOn).catch(() => setAutostartOn(false));
  }, []);

  const loaded = !!status && autostartOn !== null;
  const actionable =
    loaded &&
    ((!!status.cli_path && !status.cli_registered && !(status.temp_location && !status.mcp_path)) ||
      (status.desktop_installed && !status.desktop_ext_installed) ||
      !autostartOn);
  useEffect(() => {
    if (loaded && !actionable && !result) onSettled();
    // 초기 감지 시점 1회만 판정(사용자가 스위치를 꺼서 비활성화한 경우와 구분).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded]);

  if (!status || autostartOn === null) {
    return (
      <div className="flex justify-center py-6 text-[var(--color-ink-300)]">
        <Loader2 size={16} className="animate-spin" />
      </div>
    );
  }

  const tempNoPath = status.temp_location && !status.mcp_path;
  const codeDone = status.cli_registered;
  const codeShown = codeDone || (!!status.cli_path && !tempNoPath);
  const desktopOff = status.desktop_ext_installed && status.desktop_ext_disabled;
  const desktopDone = status.desktop_ext_installed && !status.desktop_ext_disabled;
  const desktopShown = status.desktop_installed;
  const doCode = codeShown && !codeDone && pickCode;
  const doDesktop = desktopShown && !status.desktop_ext_installed && pickDesktop;
  const doAutostart = !autostartOn && pickAutostart;
  const nothingToDo = !doCode && !doDesktop && !doAutostart;

  const run = async () => {
    setBusy(true);
    const errors: string[] = [];
    let desktopOpened = false;
    let codeOk = false;
    if (doAutostart) {
      await invoke("set_autostart", { enabled: true })
        .then(() => setAutostartOn(true))
        .catch((e) => errors.push(t(`자동 시작: ${String(e)}`, `Start at login: ${String(e)}`)));
    }
    if (doCode) {
      await invoke("connect_claude_code")
        .then(() => (codeOk = true))
        .catch((e) => {
          const err = e as Partial<ConnectError> | undefined;
          errors.push(`Claude Code: ${typeof err?.message === "string" ? err.message : String(e)}`);
        });
    }
    if (doDesktop) {
      await invoke("connect_claude_desktop")
        .then(() => (desktopOpened = true))
        .catch((e) => errors.push(t(`Claude 데스크톱: ${String(e)}`, `Claude desktop: ${String(e)}`)));
    }
    await invoke<ConnectStatus>("get_connect_status").then(setStatus).catch(() => {});
    setResult({ errors, codeOk, desktopOpened });
    setBusy(false);
    onSettled();
  };

  return (
    <div className="space-y-3">
      <p>
        {t(
          <>
            한 번 연결해 두면 <b className={em}>다시 누를 일이 없어요.</b> Claude를 켤 때마다 알아서
            붙어요.
          </>,
          <>
            Connect once and <b className={em}>you never have to again.</b> Claude attaches every
            time you open it.
          </>,
        )}
      </p>

      <div className="divide-y divide-[var(--color-ivory-300)] dark:divide-[var(--color-night-700)]">
        {codeShown && (
          <StepRow
            title="Claude Code"
            desc={t("어느 폴더에서 claude를 켜도 붙어요", "Attaches in any folder you run claude in")}
            done={codeDone || !!result?.codeOk}
            checked={pickCode}
            onToggle={() => setPickCode((v) => !v)}
          />
        )}
        {desktopShown && (
          <StepRow
            title={t("Claude 데스크톱", "Claude desktop")}
            desc={t("Claude에 설치 창이 떠요 — '설치'를 누르세요", "Claude shows an installer — press Install")}
            done={desktopDone || !!result?.desktopOpened}
            doneLabel={desktopDone ? undefined : t("설치 창 열림", "Installer open")}
            hint={desktopOff ? t("Claude 설정에서 켜 주세요", "Turn it on in Claude") : undefined}
            checked={pickDesktop}
            onToggle={() => setPickDesktop((v) => !v)}
          />
        )}
        <StepRow
          title={t("로그인할 때 Kura 켜기", "Open Kura at login")}
          desc={t("메뉴 막대에 조용히 떠 있어요", "Sits quietly in the menu bar")}
          done={autostartOn}
          checked={pickAutostart}
          onToggle={() => setPickAutostart((v) => !v)}
        />
      </div>

      {!codeShown && !desktopShown && (
        <p className="text-[12px] text-[var(--color-ink-300)]">
          {tempNoPath
            ? t(
                "Kura를 응용 프로그램 폴더로 옮겨서 열면 연결할 수 있어요.",
                "Move Kura to Applications and open it from there to connect.",
              )
            : t(
                "이 맥에서 Claude를 찾지 못했어요. 설치한 뒤 메인 화면의 연결 배지를 누르면 돼요.",
                "Couldn't find Claude on this Mac. Install it, then tap the connect badge on the main screen.",
              )}
        </p>
      )}

      {result ? (
        <div className="space-y-1.5 pt-1">
          {result.errors.length === 0 ? (
            <p className="flex items-center justify-center gap-1.5 text-[12px] text-[var(--color-accent)]">
              <Check size={13} />
              {result.desktopOpened
                ? t("됐어요. Claude 창에서 '설치'만 누르면 끝이에요.", "Done. Press Install in Claude and you're set.")
                : t("연결했어요.", "Connected.")}
            </p>
          ) : (
            <>
              {result.errors.map((e) => (
                <p key={e} className="text-[11px] leading-relaxed text-red-500/90 break-words">
                  {e}
                </p>
              ))}
              <p className="text-[11px] text-[var(--color-ink-300)]">
                {t(
                  "나머지는 메인 화면의 연결 배지에서 다시 할 수 있어요.",
                  "You can finish from the connect badge on the main screen.",
                )}
              </p>
            </>
          )}
        </div>
      ) : (
        !nothingToDo && (
          <button
            type="button"
            onClick={() => void run()}
            disabled={busy}
            className={cn(primaryBtn, "w-full")}
          >
            {busy ? <Loader2 size={15} className="animate-spin" /> : t("연결하기", "Connect")}
          </button>
        )
      )}
    </div>
  );
}
