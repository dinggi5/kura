// 큰 창 확장 공용 조각 — 접기 가능한 2단 목록(Library), 목록 항목(LibraryItem), 주소 표시(Addr), 빈/로딩 상태.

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
      className="h-full w-[228px] shrink-0 overflow-y-auto bg-surface px-3 pt-12 pb-6 flex flex-col"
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
    <p className="text-md leading-relaxed text-ink-500">
      {title}
      {body && (
        <>
          <br />
          <span className="text-md text-ink-300">{body}</span>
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
