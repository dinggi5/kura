// 설정 화면 정보 섹션(버전, 업데이트 확인·설치 승인, 오픈소스·저장 위치 안내).

import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowUpCircle, ExternalLink, Info, Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/cn";
import { useDataDirLabel } from "@/lib/dataDir";
import { GITHUB_URL } from "@/lib/helpContent";
import type { UpdateHook } from "@/lib/useUpdate";
import { primaryBtn, Switch } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";
import { Section } from "./Section";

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
    <div
      className={cn(
        "mt-4 px-4 py-4",
        isWindow ? "rounded-[var(--radius-card)] bg-surface" : "rounded-[var(--radius-control)] bg-bg",
      )}
    >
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
            {t("끝나면 앱이 저절로 다시 시작됩니다.", "Kura restarts itself when it's done.")}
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
            <p className="mt-2.5 whitespace-pre-wrap text-sm leading-relaxed text-ink-500">
              {info.notes}
            </p>
          )}
          <button
            type="button"
            onClick={() => void update.install()}
            className={cn(primaryBtn, "mt-3.5 h-10")}
          >
            <ArrowUpCircle size={15} />
            {t("지금 설치하고 다시 시작", "Install now and restart")}
          </button>
        </div>
      ) : (
        <div className="flex items-center justify-between gap-3">
          <p className="min-w-0 text-sm text-ink-500">
            {checking
              ? t("확인 중…", "Checking…")
              : upToDate
                ? t("최신 버전을 사용 중입니다.", "You're on the latest version.")
                : t("서명된 공식 릴리스만 확인해 설치합니다.", "Only signed official releases are checked and installed.")}
          </p>
          <button
            type="button"
            onClick={() => void update.check()}
            disabled={checking}
            className={cn(
              "shrink-0 inline-flex items-center gap-1.5 h-8 px-3.5 rounded-[var(--radius-pill)]",
              "text-sm font-medium tracking-tight",
              isWindow ? "bg-bg text-ink-900 hover:bg-surface-hover" : "bg-surface text-ink-900 hover:bg-surface-hover",
              "disabled:opacity-40 transition-colors duration-[var(--duration-base)]",
            )}
          >
            <RefreshCw size={12} className={cn(checking && "animate-spin")} />
            {t("업데이트 확인", "Check now")}
          </button>
        </div>
      )}

      {error && <p className="mt-2.5 text-sm leading-snug text-danger">{error}</p>}

      <div className="mt-5 flex items-center justify-between gap-3">
        <div className="min-w-0 pr-1">
          <p className="text-sm font-medium tracking-tight text-ink-900">
            {t("시작할 때 확인", "Check at startup")}
          </p>
          <p className="mt-0.5 text-sm leading-snug text-ink-500">
            {t(
              "앱을 켤 때 새 버전이 있는지 GitHub에 확인합니다(현재 버전과 IP가 GitHub에 남습니다).",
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
  const dataDir = useDataDirLabel();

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
      <div className="flex items-baseline justify-between">
        <span className="text-md font-medium tracking-tight text-ink-900">Kura</span>
        <span className="num font-mono text-sm text-ink-500">{version ? `v${version}` : "—"}</span>
      </div>

      <UpdateBlock update={update} autoCheckOn={autoCheckOn} onToggleAutoCheck={toggleAutoCheck} />

      <p className="mt-4 text-sm leading-relaxed text-ink-500">
        {t(
          "Kura는 MIT 라이선스로 소스가 공개되어 있습니다. 키와 돈을 다루는 코드를 직접 읽고, 직접 빌드해 쓸 수 있습니다.",
          "Kura's source is public under the MIT license. You can read the code that handles your key and your money, and build it yourself.",
        )}
      </p>
      <p className="mt-2 text-sm leading-relaxed text-ink-500">
        {t(
          <>
            지갑 키·설정·거래 내역은 이 컴퓨터의 <span className="font-mono text-ink-700">{dataDir}</span>{" "}
            폴더에만 저장됩니다. 외부 통신은 네 가지뿐입니다. «보안»에서 고른 RPC 서버(잔액 조회·입금
            찾기·송금 — 주소·IP 노출, 거래는 공개 체인에 기록), x402 요청 시 해당 판매 서버, GitHub
            업데이트 확인(신규 설치는 위 «시작할 때 확인» 기본 꺼짐 — 켜거나 수동 확인할 때만 요청, 이전
            설치는 기존 설정 유지), «앱»에서 보조 통화를 켠 경우의 Coinbase 시세 조회(기본 꺼짐,
            주소·잔액 미전송)입니다.
          </>,
          <>
            Your key, settings, and history stay in the <span className="font-mono text-ink-700">{dataDir}</span>{" "}
            folder on this computer. Only four external connections can happen: the RPC server picked under
            Security (balances, incoming payments, and transfers — it sees your address and IP, and sent
            transactions stay public on-chain), the seller server on x402 requests, GitHub update checks
            ("Check at startup" above is off by default on fresh installs, so Kura contacts GitHub only when
            you turn it on or check manually; earlier installs keep their existing setting), and Coinbase
            exchange rates if Secondary currency is on under App (off by default, never sends your address
            or balance).
          </>,
        )}
      </p>

      <div className="mt-4 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
          <button
            type="button"
            onClick={() => openUrl(GITHUB_URL).catch(() => {})}
            className="inline-flex items-center gap-1.5 whitespace-nowrap text-sm font-medium text-ok hover:underline transition-colors"
          >
            <ExternalLink size={13} />
            {t("소스 코드 보기", "Read the source")}
          </button>
          <button
            type="button"
            onClick={() => openUrl(PRIVACY_URL).catch(() => {})}
            className="inline-flex items-center gap-1.5 whitespace-nowrap text-sm font-medium text-ok hover:underline transition-colors"
          >
            <ExternalLink size={13} />
            {t("개인정보 처리방침", "Privacy policy")}
          </button>
        </div>
        <span className="shrink-0 text-sm text-ink-500">{t("MIT 라이선스", "MIT license")}</span>
      </div>
      {/* Pretendard OFL 1.1 라이선스 고지(전문은 fonts/LICENSE-Pretendard.txt 동봉) */}
      <p className="mt-3 text-sm text-ink-500">
        {t("글꼴 Pretendard — SIL Open Font License 1.1", "Pretendard typeface — SIL Open Font License 1.1")}
      </p>
    </Section>
  );
}
