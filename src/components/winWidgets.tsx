// 큰 창 확장 공용 조각 — 접기 가능한 2단 목록(Library), 목록 항목(LibraryItem), 주소(Addr), 게이지(Gauge), 고스트 버튼(GhostButton), 빈/로딩 상태.

import { useState, type ReactNode } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink, PanelLeft } from "lucide-react";
import { cn } from "@/lib/cn";
import { shortenAddress } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useCopy } from "@/lib/useCopy";
import { IconButton, Selectable, Skel, useDelayed } from "./winBase";

/** 2단 화면 왼쪽 접기 가능한 회색 목록 단(228px, bg-surface). */
export function Library({
  children,
  onCollapse,
  label,
}: {
  children: ReactNode;
  onCollapse: () => void;
  label?: string;
}) {
  return (
    <nav
      aria-label={label}
      className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-[calc(var(--window-top)-12px)] pb-6 flex flex-col"
    >
      <div className="flex justify-end px-1 mb-1 shrink-0">
        <IconButton label={t("목록 접기", "Hide list")} onClick={onCollapse}>
          <PanelLeft size={15} />
        </IconButton>
      </div>
      <div className="flex-1 min-h-0">{children}</div>
    </nav>
  );
}

/** 2단 목록 한 줄 — 제목 + 고정폭 보조 메타 + 선택적 활성 점. */
export function LibraryItem({
  on,
  onPick,
  name,
  meta,
  accent,
}: {
  on: boolean;
  onPick: () => void;
  name: string;
  meta: string;
  accent?: boolean;
}) {
  return (
    <li>
      <Selectable on={on} onClick={onPick} className="px-3 py-2">
        <span className="flex items-center gap-2 min-w-0">
          {accent && <span aria-hidden className="w-1.5 h-1.5 shrink-0 rounded-full bg-ok" />}
          <span
            className={cn("truncate text-md", on ? "text-ink-900 font-semibold" : "text-ink-700")}
            title={name}
          >
            {name}
          </span>
        </span>
        <span className="mt-0.5 block text-sm num truncate text-ink-500">{meta}</span>
      </Selectable>
    </li>
  );
}

/** 한도·예산 게이지 — 남은 몫 숫자와 토스 블루 진행 막대로 위계를 만든다. */
export function Gauge({
  title,
  status,
  total,
  value,
  fill,
  muted,
  warn,
  track = true,
  compact = false,
  action,
}: {
  title: string;
  status?: ReactNode;
  total: string;
  value: string;
  fill: number;
  muted?: boolean;
  warn?: boolean;
  track?: boolean;
  compact?: boolean;
  action?: ReactNode;
}) {
  const clamped = Math.min(1, Math.max(0, fill));
  const showTrack = clamped > 0 || (!muted && !warn && track);
  return (
    <div className="min-w-0">
      <div
        className={cn(
          "flex items-baseline justify-between gap-3 text-sm text-ink-500",
          compact ? "mb-1.5" : "mb-2",
        )}
      >
        <span className="inline-flex items-baseline gap-1.5 min-w-0 truncate">
          <span className="truncate">{title}</span>
          {status && (
            <>
              <span aria-hidden>·</span>
              <span className="shrink-0">{status}</span>
            </>
          )}
        </span>
        <span className="num shrink-0">{total}</span>
      </div>
      <div className={cn("flex items-baseline justify-between gap-3", compact ? "mb-2" : "mb-2.5")}>
        <div
          className={cn(
            "num font-semibold min-w-0 truncate",
            warn
              ? "text-danger text-md"
              : muted
                ? cn("text-ink-500", compact ? "text-md" : "text-lg")
                : cn("text-ink-900", compact ? "text-md" : "text-lg"),
          )}
        >
          {value}
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </div>
      <div
        role="progressbar"
        aria-label={title}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(clamped * 100)}
        aria-valuetext={value}
        className={cn("h-1 rounded-full overflow-hidden", showTrack && "bg-line")}
      >
        {clamped > 0 && (
          <div
            className="h-full rounded-full bg-ok transition-[width] duration-[var(--duration-slow)] ease-[var(--ease-standard)]"
            style={{ width: `${clamped * 100}%`, minWidth: 6 }}
          />
        )}
      </div>
    </div>
  );
}

/** 절제된 알약형 보조 버튼 — 홈의 받기·보내기(lg) 및 상단 보조 동작(md). */
export function GhostButton({
  onClick,
  children,
  disabled,
  active,
  size = "md",
}: {
  onClick: () => void;
  children: ReactNode;
  disabled?: boolean;
  active?: boolean;
  size?: "md" | "lg";
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      aria-pressed={active}
      className={cn(
        "disabled:opacity-45 disabled:pointer-events-none",
        "inline-flex items-center text-md font-semibold rounded-[var(--radius-pill)]",
        "transition-colors duration-[var(--duration-fast)]",
        size === "lg" ? "h-11 min-w-[132px] px-5 justify-center gap-2" : "h-9 px-4 gap-1.5",
        active
          ? "bg-ok-tint text-ok border border-ok/40"
          : "bg-bg text-ink-700 border border-line hover:text-ink-900 hover:bg-surface",
      )}
    >
      {children}
    </button>
  );
}

/** 주소·해시 한 줄 — 평소에는 축약하고 누르면 전체 펼침 + 복사 + 탐색기 링크. */
export function Addr({
  value,
  explorer,
  className,
  size = "sm",
}: {
  value: string;
  explorer?: string;
  className?: string;
  size?: "sm" | "md";
}) {
  const [open, setOpen] = useState(false);
  const [copied, copy, copiedText] = useCopy();
  const short = shortenAddress(value);
  return (
    <span className={cn("inline-flex items-baseline gap-0.5 min-w-0 max-w-full leading-5", className)}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title={open ? t("줄이기", "Shorten") : t("전체 보기", "Show full")}
        aria-expanded={open}
        className={cn(
          size === "md" ? "text-md" : "text-sm",
          "font-mono leading-5 text-left select-text rounded-md px-1 -mx-1 hover:bg-surface transition-colors",
          open && "break-all",
        )}
      >
        {open ? value : short}
      </button>
      <IconButton label={t("복사", "Copy")} onClick={() => void copy(value)} className="w-6 h-6 -my-0.5 self-center">
        {copied && copiedText === value ? <Check size={13} className="text-ok" /> : <Copy size={13} />}
      </IconButton>
      {explorer && (
        <IconButton
          label={t("탐색기에서 보기", "View in explorer")}
          onClick={() => void openUrl(explorer).catch(() => {})}
          className="w-6 h-6 -my-0.5 self-center"
        >
          <ExternalLink size={13} />
        </IconButton>
      )}
    </span>
  );
}

/** 빈 상태 — 일러스트 없이 문장 한두 줄로만 표시한다. */
export function Empty({ title, body }: { title: string; body?: string }) {
  return (
    <p className="text-md leading-relaxed text-ink-700">
      {title}
      {body && (
        <>
          <br />
          <span className="text-md text-ink-500">{body}</span>
        </>
      )}
    </p>
  );
}

/** 300ms 이상 걸릴 때만 무채색 자리표시자를 그린다. */
export function Loading() {
  const late = useDelayed(true, 300);
  if (!late) return null;
  return (
    <div className="flex flex-col gap-4" role="status" aria-label={t("불러오는 중", "Loading")}>
      {[0, 1, 2].map((i) => (
        <div key={i} className="flex items-center justify-between gap-6">
          <Skel className="h-3.5 w-2/5" />
          <Skel className="h-3.5 w-16" />
        </div>
      ))}
    </div>
  );
}
