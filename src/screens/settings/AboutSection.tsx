// 설정 «정보» 묶음 — 버전 · 앱 업데이트 · 오픈소스 링크 · 라이선스 고지.

import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowUpCircle, ExternalLink, Info, Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { GITHUB_URL } from "@/lib/helpContent";
import type { UpdateHook } from "@/lib/useUpdate";
import { primaryBtn } from "@/components/ui";
import { t } from "@/lib/i18n";
import { RowGroup, Section, ToggleRow } from "./Section";

const PRIVACY_URL = "https://dinggi5.github.io/kura/privacy/";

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
    <RowGroup>
      <div className="win:px-0 win:py-3 px-3.5 py-3">
        {installing ? (
          <div>
            <p className="flex items-center gap-2 text-md font-medium tracking-tight text-ink-900">
              <Loader2 size={14} className="animate-spin text-ok" />
              {t("업데이트 설치 중…", "Installing the update…")}
            </p>
            <div className="mt-3 h-1.5 w-full overflow-hidden rounded-full bg-line">
              <div
                className={cn(
                  "h-full bg-ok transition-[width] duration-[var(--duration-base)]",
                  pct === null && "animate-pulse w-1/3",
                )}
                style={pct === null ? undefined : { width: `${pct}%` }}
              />
            </div>
            <p className="mt-2.5 text-sm text-ink-500">
              {pct === null
                ? t(
                    `${fmtBytes(progress?.downloaded ?? 0)} 받는 중`,
                    `${fmtBytes(progress?.downloaded ?? 0)} downloaded`,
                  )
                : `${pct}% · ${fmtBytes(progress?.downloaded ?? 0)}`}
              {" — "}
              {t("끝나면 앱이 다시 시작됩니다.", "Kura restarts when done.")}
            </p>
          </div>
        ) : info ? (
          <div>
            <div className="flex items-baseline justify-between gap-3">
              <p className="text-md font-medium tracking-tight text-ink-900">
                {t(
                  <>
                    새 버전 <span className="num font-mono">{info.version}</span>
                  </>,
                  <>
                    Version <span className="num font-mono">{info.version}</span> is available
                  </>,
                )}
              </p>
              <span className="num font-mono text-sm text-ink-500">
                {t(`지금 ${info.current_version}`, `now ${info.current_version}`)}
              </span>
            </div>
            {info.notes && (
              <p className="mt-2 whitespace-pre-wrap text-sm leading-relaxed text-ink-500">
                {info.notes}
              </p>
            )}
            <button
              type="button"
              onClick={() => void update.install()}
              className={cn(primaryBtn, "mt-3.5 h-10 win:w-auto win:px-5")}
            >
              <ArrowUpCircle size={15} />
              {t("지금 설치하고 다시 시작", "Install now and restart")}
            </button>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-3">
            <div className="min-w-0">
              <p className="text-md font-medium tracking-tight text-ink-900">
                {t("앱 업데이트", "App updates")}
              </p>
              <p className="mt-0.5 text-sm text-ink-500">
                {checking
                  ? t("확인 중…", "Checking…")
                  : upToDate
                    ? t("최신 버전을 사용 중입니다.", "You're on the latest version.")
                    : t("서명된 공식 릴리스만 확인해 설치합니다.", "Only signed official releases are checked and installed.")}
              </p>
            </div>
            <button
              type="button"
              onClick={() => void update.check()}
              disabled={checking}
              className={cn(
                "shrink-0 inline-flex items-center gap-1.5 h-8 px-3.5 rounded-[var(--radius-pill)]",
                "text-sm font-medium tracking-tight bg-surface text-ink-900 hover:bg-surface-hover",
                "disabled:opacity-40 transition-colors duration-[var(--duration-fast)]",
              )}
            >
              <RefreshCw size={12} className={cn(checking && "animate-spin")} />
              {t("확인", "Check")}
            </button>
          </div>
        )}
        {error && <p className="mt-2.5 text-sm leading-snug text-danger">{error}</p>}
      </div>

      <ToggleRow
        title={t("시작할 때 확인", "Check at startup")}
        desc={t(
          "앱을 켤 때 GitHub에서 새 버전을 확인합니다.",
          "Checks GitHub for a new version on launch.",
        )}
        checked={autoCheckOn}
        onToggle={onToggleAutoCheck}
      />
    </RowGroup>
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
    <Section icon={<Info size={15} className="text-ok" />} title={t("정보", "About")} delay={0.15}>
      <p className="text-md font-medium text-ink-900">Kura</p>
      <p className="mt-0.5 num text-sm text-ink-300">{version ? `v${version}` : "—"}</p>

      <UpdateBlock update={update} autoCheckOn={autoCheckOn} onToggleAutoCheck={toggleAutoCheck} />

      <p className="mt-5 text-md leading-relaxed text-ink-500">
        {t("Kura는 코드가 오픈 소스로 공개되어 있습니다.", "Kura's code is open source.")}
      </p>

      <div className="mt-4 flex flex-col items-start gap-1.5 text-sm">
        <button
          type="button"
          onClick={() => openUrl(GITHUB_URL).catch(() => {})}
          className="inline-flex items-center gap-1.5 text-ink-700 hover:underline"
        >
          <ExternalLink size={12} />
          {t("소스 코드 보기", "View source code")}
        </button>
        <button
          type="button"
          onClick={() => openUrl(PRIVACY_URL).catch(() => {})}
          className="inline-flex items-center gap-1.5 text-ink-700 hover:underline"
        >
          <ExternalLink size={12} />
          {t("개인정보 처리방침", "Privacy policy")}
        </button>
        <button
          type="button"
          onClick={() => openUrl(`${GITHUB_URL}/blob/main/LICENSE`).catch(() => {})}
          className="inline-flex items-center gap-1.5 text-ink-700 hover:underline"
        >
          <ExternalLink size={12} />
          {t("오픈소스 라이선스", "Open Source License")}
        </button>
        {/* Pretendard OFL 1.1 라이선스 고지(전문은 public/fonts/LICENSE-Pretendard.txt 동봉) */}
        <span className="mt-1 text-ink-300">
          {t(
            "글꼴 Pretendard(한글, SIL OFL 1.1) · Helvetica Neue(macOS 시스템)",
            "Fonts Pretendard (Hangul, SIL OFL 1.1) · Helvetica Neue (macOS system)",
          )}
        </span>
        <span className="text-ink-300">{t("MIT 라이선스", "MIT License")}</span>
      </div>
    </Section>
  );
}
