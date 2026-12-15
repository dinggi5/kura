// 설정 화면 정보 섹션(버전, 업데이트 확인·설치 승인, 오픈소스·저장 위치 안내).

import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowUpCircle, ExternalLink, Info, Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL } from "@/lib/helpContent";
import type { UpdateHook } from "@/lib/useUpdate";
import { primaryBtn, Switch } from "@/components/ui";
import { t } from "@/lib/i18n";
import { Section } from "./SettingsPrimitives";

function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/** 업데이트 확인·설치 승인 블록(설치는 사용자 클릭 시에만 실행). */
function UpdateBlock({
  update,
  autoCheckOn,
  onToggleAutoCheck,
}: {
  update: UpdateHook;
  autoCheckOn: boolean;
  onToggleAutoCheck: () => void;
}) {
  const { info, checking, installing, progress, error, upToDate } = update;
  const pct =
    progress && progress.total
      ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
      : null;

  return (
    <div className="mt-4 rounded-[var(--radius-card)] border border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] px-4 py-3.5">
      {installing ? (
        <div>
          <p className="flex items-center gap-2 text-[13px] tracking-tight">
            <Loader2 size={13} className="animate-spin text-[var(--color-accent)]" />
            {t("업데이트 설치 중…", "Installing the update…")}
          </p>
          <div className="mt-2.5 h-1 w-full overflow-hidden rounded-full bg-[var(--color-ivory-400)] dark:bg-[var(--color-night-700)]">
            <div
              className={cn(
                "h-full bg-[var(--color-accent)] transition-[width] duration-[var(--duration-base)]",
                pct === null && "animate-pulse w-1/3",
              )}
              style={pct === null ? undefined : { width: `${pct}%` }}
            />
          </div>
          <p className="mt-2 text-[11px] text-[var(--color-ink-300)]">
            {pct === null
              ? t(
                  `${fmtBytes(progress?.downloaded ?? 0)} 받는 중`,
                  `${fmtBytes(progress?.downloaded ?? 0)} downloaded`,
                )
              : `${pct}% · ${fmtBytes(progress?.downloaded ?? 0)}`}
            {" — "}
            {t("끝나면 앱이 저절로 다시 시작돼요.", "Kura restarts itself when it's done.")}
          </p>
        </div>
      ) : info ? (
        <div>
          <div className="flex items-baseline justify-between gap-3">
            <p className="text-[13px] tracking-tight">
              {t(
                <>
                  새 버전 <span className="num font-mono">{info.version}</span>
                </>,
                <>
                  Version <span className="num font-mono">{info.version}</span> is available
                </>,
              )}
            </p>
            <span className="num font-mono text-[11px] text-[var(--color-ink-300)]">
              {t(`지금 ${info.current_version}`, `now ${info.current_version}`)}
            </span>
          </div>
          {info.notes && (
            <p className="mt-2 whitespace-pre-wrap text-[11px] leading-snug text-[var(--color-ink-500)]">
              {info.notes}
            </p>
          )}
          <button
            type="button"
            onClick={() => void update.install()}
            className={cn(primaryBtn, "mt-3 h-9 text-[13px]")}
          >
            <ArrowUpCircle size={14} />
            {t("지금 설치하고 다시 시작", "Install now and restart")}
          </button>
        </div>
      ) : (
        <div className="flex items-center justify-between gap-3">
          <p className="min-w-0 text-[12px] text-[var(--color-ink-500)]">
            {checking
              ? t("확인 중…", "Checking…")
              : upToDate
                ? t("최신 버전이에요.", "You're on the latest version.")
                : t("업데이트를 확인할 수 있어요.", "You can check for an update.")}
          </p>
          <button
            type="button"
            onClick={() => void update.check()}
            disabled={checking}
            className={cn(
              "shrink-0 inline-flex items-center gap-1.5 h-8 px-3 rounded-[var(--radius-pill)]",
              "text-[12px] tracking-tight",
              "border border-[var(--color-ivory-400)] dark:border-[var(--color-night-700)]",
              "hover:border-[var(--color-accent)] disabled:opacity-40",
              "transition-colors duration-[var(--duration-base)]",
            )}
          >
            <RefreshCw size={12} className={cn(checking && "animate-spin")} />
            {t("업데이트 확인", "Check now")}
          </button>
        </div>
      )}

      {error && <p className="mt-2 text-[11px] leading-snug text-red-500">{error}</p>}

      <div className="mt-3 flex items-center justify-between gap-3 border-t border-[var(--color-ivory-300)] dark:border-[var(--color-night-700)] pt-3">
        <div className="min-w-0 pr-1">
          <p className="text-[12px] tracking-tight">{t("시작할 때 확인", "Check at startup")}</p>
          <p className="mt-0.5 text-[11px] leading-snug text-[var(--color-ink-300)]">
            {t(
              "앱을 켤 때 새 버전이 있는지 깃허브에 물어봐요(현재 버전과 IP가 그쪽에 남아요).",
              "On launch, Kura asks GitHub whether a new version exists (your current version and IP show up there).",
            )}
          </p>
        </div>
        <Switch
          checked={autoCheckOn}
          onToggle={onToggleAutoCheck}
          label={t("시작할 때 확인", "Check at startup")}
        />
      </div>
    </div>
  );
}

export function AboutSection({ update, autoCheck }: { update: UpdateHook; autoCheck: boolean }) {
  const [version, setVersion] = useState<string | null>(null);
  const [autoCheckOn, setAutoCheckOn] = useState(autoCheck);

  useEffect(() => {
    let alive = true;
    getVersion()
      .then((v) => alive && setVersion(v))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => setAutoCheckOn(autoCheck), [autoCheck]);

  async function toggleAutoCheck() {
    const next = !autoCheckOn;
    setAutoCheckOn(next);
    try {
      await invoke("set_auto_check_update", { enabled: next });
    } catch {
      setAutoCheckOn(!next);
    }
  }

  return (
    <Section icon={<Info size={13} className="text-[var(--color-accent)]" />} title={t("정보", "About")} delay={0.2}>
      <div className="flex items-baseline justify-between">
        <span className="text-[13px] tracking-tight">Kura</span>
        <span className="num font-mono text-[11px] text-[var(--color-ink-300)]">
          {version ? `v${version}` : "—"}
        </span>
      </div>

      <UpdateBlock update={update} autoCheckOn={autoCheckOn} onToggleAutoCheck={toggleAutoCheck} />

      <p className="mt-3 text-[13px] leading-relaxed text-[var(--color-ink-500)]">
        {t(
          "Kura는 소스 코드가 MIT 라이선스로 공개돼 있어요. 열쇠와 돈을 다루는 코드를 직접 읽어 확인하고, 직접 빌드해서 쓸 수 있어요.",
          "Kura's source is public under the MIT license. You can read the code that handles your key and your money, and build it yourself.",
        )}
      </p>
      <p className="mt-1.5 text-[11px] leading-snug text-[var(--color-ink-300)]">
        {t(
          <>
            지갑 키·설정·거래 내역은 이 컴퓨터의 <span className="font-mono">~/.jigap</span>{" "}
            폴더에만 저장돼요. 잔액을 확인하고 송금할 때만 위에서 고른 RPC 서버로 요청이 나가요 —
            그쪽은 내 주소를 볼 수 있고, 보낸 거래는 공개 블록체인에 남아요.
          </>,
          <>
            Your key, settings, and history stay in the <span className="font-mono">~/.jigap</span>{" "}
            folder on this computer. Requests only leave for the RPC server you picked above, to read
            balances and send payments — that server can see your address, and payments you send stay
            on a public blockchain.
          </>,
        )}
      </p>

      <div className="mt-4 flex items-center justify-between">
        <button
          type="button"
          onClick={() => openUrl(GITHUB_URL).catch(() => {})}
          className="inline-flex items-center gap-1.5 text-[12px] text-[var(--color-accent)] hover:underline transition-colors"
        >
          <ExternalLink size={12} />
          {t("소스 코드 보기", "Read the source")}
        </button>
        <span className="text-[11px] text-[var(--color-ink-300)]">{t("MIT 라이선스", "MIT license")}</span>
      </div>
      {/* Pretendard OFL 1.1 라이선스 고지(전문은 fonts/LICENSE-Pretendard.txt 동봉) */}
      <p className="mt-3 text-[10px] text-[var(--color-ink-300)]">
        {t("글꼴 Pretendard — SIL Open Font License 1.1", "Pretendard typeface — SIL Open Font License 1.1")}
      </p>
    </Section>
  );
}
