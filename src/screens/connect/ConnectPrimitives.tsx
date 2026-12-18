// AI 연결 화면 공용 UI 조각(코드 박스, 설치본 버전 불일치 경고, 상태 태그, 섹션 틀).

import { Check } from "lucide-react";
import { cn } from "@/lib/cn";
import { cardBase } from "@/components/ui";
import { t } from "@/lib/i18n";
import { isWindow } from "@/lib/win";

export const connectEm = "font-semibold text-ink-900";

export function CodeBox({ text }: { text: string }) {
  return (
    <div
      className={cn(
        "px-3.5 py-2.5 rounded-[var(--radius-control)] font-mono text-sm leading-relaxed text-ink-900 select-all break-all whitespace-pre-wrap",
        isWindow ? "bg-surface" : "bg-bg border border-line",
      )}
    >
      {text}
    </div>
  );
}

/** 임시 위치 실행 중 설치본 버전이 다를 때 표시하는 전역 경고(모든 클라이언트 카드에 공통 영향). */
export function StaleInstallNote({ installed, running }: { installed: string; running: string }) {
  return (
    <div className="px-4 py-3.5 rounded-[var(--radius-card)] bg-danger-tint">
      <p className="text-sm leading-relaxed text-ink-900">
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

export function StateTag({ ok, label }: { ok?: boolean; label: string }) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 text-sm tracking-tight",
        ok ? "text-ok font-medium" : "text-ink-500",
      )}
    >
      {ok && <Check size={12} />}
      {label}
    </span>
  );
}

export function ClientCard({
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
    <section className={cn(!isWindow && cn(cardBase, "px-5 py-4"))}>
      <div className="flex items-center justify-between gap-3">
        <h2 className="flex items-center gap-2 text-md font-semibold tracking-tight text-ink-900">
          <span className="text-ink-500">{icon}</span>
          {title}
        </h2>
        {tag}
      </div>
      <div className="mt-2.5 text-sm leading-relaxed text-ink-500">{children}</div>
    </section>
  );
}
